# Moving the Ruby bindings into Rust

Status: **done, and the C++ is gone.** Every Ruby method the engine defines is
written in Rust (`crates/susanoo-ruby`). `binding/` was the last C++ in the
engine; it is deleted, together with `runtime/mkxp-z` and the C ABI (2026-11-22,
`docs/cpp-free.md`). The sections below are the wave-by-wave record of that
move, so they speak about `binding/` files in the past tense; nothing of them
is still in the tree.

Wave 7 moved `FileInt`, `Kernel.load_data`/`save_data`, `Marshal.load`,
`HTTPLite` with `HTTPLite::JSON`, and `MiniFFI`/`Win32API` into Rust
(`crates/susanoo-ruby/src/{filesystem,http,miniffi}.rs`), and `binding/` lost 787
of its 7.9k lines. `filesystem.rs` later grew the save overlay — the stock RGSS
save names are the game's app-owned save directory, not its folder
(`docs/saves.md`).

Wave 8 moved the engine's own modules — `System`, `CFG`, the `Kernel` methods
the engine adds, `String#to_utf8` and the globals — into
`crates/susanoo-ruby/src/engine_module.rs`, and what was left of
`binding-mri.cpp` is `binding/ruby-bootstrap.cpp`: the host contract. The VM
is `crates/susanoo-ruby/src/vm.rs` and the script runner and backtrace are
`crates/susanoo-ruby/src/runner.rs` (both 2026-11-22). `module_rpg.cpp` went
with the engine modules (its arrays are compiled into the bootstrap and handed
to Rust).

Status: wave 1 merged (`Color`, `Tone`, `Rect`, `Table` and the binding
foundation in `crates/susanoo-ruby/src/binding.rs`; the typed data, the
allocators and the objects are Rust's too now — `crates/susanoo-ruby/src/
typed.rs` and the host's `values_host.rs` — so nothing of wave 1 is C++). Waves 5 and 6 are done on their branch: `Sprite`, `Plane`,
`Viewport`, `Window` (RGSS1 and RGSS2/3) and `Tilemap` (RGSS1 with
`TilemapAutotiles`, RGSS2/3 with `Tilemap::BitmapArray`) live in
`crates/susanoo-ruby`; the C++ that remains for them is
`binding/scene-ruby.cpp` (the typed data, the allocators, the class objects and
the dispatch to each element's own getter and setter) behind their own table,
`runtime/mkxp-z/src/susanoo-host-ruby-scene.h`. **`Plane` (and, since 2026-11-22, `Sprite` and `Viewport`) has no C++ half at
all**, the way `Font` and `Bitmap` do not: its class, typed data, allocator,
free function and methods are `crates/susanoo-ruby/src/plane.rs`'s (a
`Viewport`'s are `viewport.rs`'s), and the scene reaches its object through a
plan entry (`docs/cpp-free.md`, "An element with no C++ object" and "Viewport
with no C++ object"). The seven binding files and the
three helper headers only they used are deleted;
`binding/disposable-binding.h` stays for wave 4's `bitmap-binding.cpp`. This
file is the plan and the referee; it is not a description of finished work.

## Why

`binding/` is 7.9k lines of C++ whose only job is the Ruby surface: parse
arguments, coerce types, raise the right exception with the right message, wrap
a C++ object into a Ruby object. It is the last large C++ block in the engine
that is not the ABI itself, and it no longer needs C++: `magnus` (over `rb-sys`,
both production Rust, the same stack YJIT is written in) wraps every Ruby call
in `rb_protect`, so a Ruby exception comes back as a `Result` instead of a
`longjmp` through a Rust frame. That was the only reason to keep the glue in
C++.

The engine already has room for this: `MkxpzHostRuby` (`mkxpz_set_host_ruby`)
lets the host define classes into the VM the engine started, and
`binding-mri.cpp` calls it last, so a Rust class can replace an engine class
without a C++ peer noticing. `crates/susanoo-ruby` is that host.

## What a ported class looks like

A class moves **whole**: the class and its parent, its constants, every method
with its real arity, the exact argument coercion (`rb_get_args` semantics), the
exact exception class and message text, the exact return values — including the
quirks, such as a setter returning its argument.

The **state stays where it is**. A `Sprite` still owns a C++ `Color`; Ruby still
receives that object. Rust therefore reaches the object through a narrow,
append-only accessor on the host ABI (`...Of(VALUE self)` returning the opaque
handle the C++ typed data holds) and then uses the host tables that already own
the state (`etc_host.rs`, `table` ops, `bitmap_host.rs`, …). No second copy of
any state, no mirror that can drift.

Ported classes are defined from `susanoo_ruby::define`, in the same order the
engine defines them today.

## Why a Ruby frame is safe here

Checked against this engine's Ruby 3.1 before the first class moved
(an embedded VM, `magnus` 0.9 over `rb-sys`):

- a Rust method that returns `Err(Error::new(TypeError, "wrong argument type
  String (expected Integer)"))` raises exactly that in Ruby, catchable by the
  game's own `rescue`;
- a Ruby method that raises, called *from* Rust, comes back as `Err` — the
  exception is caught by `rb_protect` inside `magnus`, so no `longjmp` passes
  through a Rust frame;
- 200 000 Rust-wrapped objects collected by `GC.start` without a crash.

That is the whole reason the glue can leave C++: `rb_protect` replaces the
`longjmp` the C++ glue used to rely on.

## Lessons that cost time

- **A cache can hide your change.** The engine keeps a path cache in
  `XDG_DATA_HOME`; a stale one answers for a script that has since changed, and
  the dump then shows the old surface. `tests/rbsurface/dump.sh` uses a fresh
  data directory per run for that reason. If your probe "does not see the new
  code", check this before anything else.
- **Read the getter the object was filled through.** Wave 1's `Rect` came out
  as `0,0,0,0` because the values were stored as ints (the C++ `Rect` has int
  fields) and read back with a helper that only matched doubles and otherwise
  returned the default. None of the 1001 unit tests saw it; the surface dump
  did, in one line.
- **"The baseline is wrong" is usually not true.** Wave 1's first report
  claimed the C++ refused extra arguments in release builds. The measured
  baseline showed it accepting them, and `NDEBUG` compiles the arity check out,
  so release accepts too. Measure, then explain.
- **A wave's ABI is one header**, not one per class: wave 7 hands Rust the host
  tables that already exist (`MkxpzHostVfs`, `MkxpzHostHttp`, `MkxpzHostJson`)
  through a single getter instead of inventing per-class calls.
- **A string copied for C needs the NUL the C++ never added.** Ruby's
  `RSTRING_PTR` is NUL-terminated; the bytes of the same string copied into a
  Rust buffer are not, and `strlen` then reads whatever follows. Wave 7's
  `Win32API` test caught it as `strlen("abc") == 6`.
- **The surface pins the build's git hash.** `System::VERSION` is
  `MKXPZ_VERSION "/" MKXPZ_GIT_HASH`, and the hash comes from
  `git rev-parse --short=7 HEAD` at build time
  (`crates/susanoo-app/build.rs`), so `check.sh` normalises it. Every other
  line is the surface; the hash is a build artefact, not a behaviour change.

## The referee

`tests/rbsurface/dump.sh` runs `tests/game/rbsurface.rb` in the desktop engine
headless (its own `Xvfb`, no launcher, no device) and writes what a script can
observe: every class and ancestor, every constant, every method with its arity,
the exact message of every wrong call, the Marshal bytes of the value classes,
and what `dispose`/`disposed?` do. Capture it before a port and after it; the
`diff` must be empty.

Goldens (`tests/golden/check.sh`) and the two test games remain the referee for
behaviour that draws.

## Waves

Line counts are the C++ being removed.

| Wave | Files | Lines | Notes |
|---|---|---|---|
| 1 | `etc-binding.cpp`, `table-binding.cpp`, `serializable-binding.h`, `binding-util.h` foundation | ~970 | the foundation every later wave builds on |
| 2 | `audio-binding.cpp`, `input-binding.cpp` | 858 | `Input`'s frame capture is already in `devices.rs` |
| 3 | `font-binding.cpp`, `graphics-binding.cpp` | 774 | `graphics-binding` also carries `RGSSError` on the thread boundary |
| 4 | `bitmap-binding.cpp` | 981 | the largest single file; `bitmap_host.rs` already owns the pixels |
| 5 | `sprite-binding.cpp`, `plane-binding.cpp`, `viewport-binding.cpp`, `window-binding.cpp`, `windowvx-binding.cpp`, `sceneelement-binding.h`, `flashable-binding.h`, `disposable-binding.h` | ~950 | the scene elements; they share the `ViewportElement` helpers |
| 6 | `tilemap-binding.cpp`, `tilemapvx-binding.cpp` | 384 | |
| 7 | `filesystem-binding.cpp`, `http-binding.cpp`, `miniffi-binding.cpp`, `module_rpg.cpp` | 957 | `miniffi.cpp`/`.h` too; done in Rust, except `module_rpg.cpp`, which moved to wave 8 with the file it belongs to |
| 8 | `binding-mri.cpp`, `module_rpg.cpp` | 1254 | the engine module itself: `System`, `CFG`, `print`/`p`/`msgbox`, `rgss_main`/`rgss_stop`, `caller`, `String#to_utf8`, the globals and `module RPG`; the VM (`vm.rs`) and the script runner (`runner.rs`) moved out of `binding/ruby-bootstrap.cpp` on 2026-11-22 |

## Working on several waves at once

Waves 3 and up touch disjoint files and can run in parallel worktrees, but they
share `crates/susanoo-ruby/src/binding.rs` (the waves of 2026-11-21/22 are
history: `binding/` no longer exists). Rules that kept the merges trivial:

- a wave puts its classes in its own module (`audio.rs`, `input.rs`, …) and
  registers them from `lib.rs` with one added line;
- a helper that only one wave needs lives in that wave's module, not in
  `binding.rs`;
- a helper that several waves need is appended to the **end** of
  `binding.rs`, never in the middle;
- the wave deletes its own `binding/*.cpp` file and touches
  `binding/meson.build` only on the line that names it.

Every wave ran `tests/rbsurface/check.sh` before it reported, and the Lead ran
goldens and the two test games after the merge.

After wave 8 the Ruby glue was Rust, with the engine's own `binding/` left for
the last step. **That step is done (2026-11-22)**: the engine's tables are
`crates/susanoo-app/src/ruby_host.rs` and `graphics_engine.rs`,
`Terminate`/`Reset` are a `MkxpzRubyFailure` value instead of a `throw`, the VM
is `crates/susanoo-ruby/src/vm.rs`, the runner
`crates/susanoo-ruby/src/runner.rs`, and `binding/` and `runtime/mkxp-z` are
deleted (`docs/cpp-free.md`). The classes, typed data, allocators and
`dispose`/`disposed?` are `crates/susanoo-ruby`'s; their state is
`crates/susanoo-app`'s (`font_host.rs`, `bitmap_host.rs`, `scene_host.rs`,
`values_host.rs`). The only C left is mkxp-z's Ruby 3.1 fork.
