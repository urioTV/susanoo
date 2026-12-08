# Deleting the engine's C++ (history)

> **Status: complete, and this file is a historical record.** The engine is
> Rust; the C++ wave plan below is what was done, in order, and why. The
> current structure is in [rust-engine.md](rust-engine.md); the current Android
> packaging is in [android.md](android.md).
>
> Read these as they were written: `runtime/mkxp-z`, `binding/`, `display/`,
> `susanoo-host*.h` are the deleted C++ tree; `susanoo-ui`, `winit`, `egui`,
> `apps/desktop` and `android/app` (NativeActivity) were removed by the later
> engine-only, Android-only cutover. The "What has to be true at the end" section
> pictured a `crates/susanoo-engine-*` family; the tree ended with the crates in
> `Cargo.toml` (`susanoo-app`, `susanoo-ruby`, `susanoo-scene`, …) instead.

**Done (2026-11-22).** There is no C++ engine left: `runtime/mkxp-z`,
`susanoo-host.cpp`, the `susanoo-host*.h` tables and the Meson build are
deleted, and the C ABI step below closed the last one. The rest of this file is
the wave-by-wave record. **Where it stood before the last step**: *every*
display class is gone from C++, and so is
`binding/scene-ruby.cpp` with the scene element base it held. `Plane`'s,
`Sprite`'s, `Viewport`'s, both `Window`s' and both `Tilemap`s' class, typed
data, allocator, free function, views and methods are
`crates/susanoo-ruby/src/{plane,sprite,viewport,window,window_vx,tilemap,
tilemap_vx}.rs`'s; their object, element records, layer records and disposable
record are `crates/susanoo-app/src/scene_host.rs`'s, and the frame's composition
plan names what each entry *is* — and, for an object drawn in several pieces,
which piece it draws — so the engine can draw a hosted element without a C++
`SceneElement` (below, "An element with no C++ object", "A second element with
no C++ object", "The two Windows with no C++ object", "Viewport with no C++
object" and "The two Tilemaps with no C++ object"). What the engine still walks
is a scene record's lists — the members, a geometry change, a viewport's clip
and effects, the plan — and it drew them in `display/graphics.cpp`, which held
the screen's `Scene` composite and the three calls the classes make on the
engine (`MkxpzEngineRubyScene`, which `binding/tables.cpp` had until 2026-11-22).
That removed the C++ `SceneElement`, `ViewportElement`, `Disposable` and
`Flashable` bases and `binding/scene-ruby.cpp` itself. **`display/graphics.cpp`
is gone as well** (2026-11-22, below, "The Graphics facade, gone"): the screen's
record, the composite and the three scene calls are
`crates/susanoo-app/src/graphics_engine.rs`'s and `scene_host.rs`'s, and the
engine has **five** `.cpp` files left.

Status (2026-11-22): waves 1 done and device-verified; wave 2's **scene base is
done** (below), so are a sprite's, a plane's, a viewport's, a window's and both
tilemaps' own state, and **`Plane`, `Sprite`, both `Window`s, `Viewport` and both
`Tilemap`s are Rust objects outright** (below) — the first four classes whose C++ facade, typed data and
switchboard cases are deleted, and 2b (render frame, dead code) partly merged; step 1 of "what is left" done for the
value classes (their typed data, allocators and Marshal forms are Rust's, and
`binding/tables.cpp` lost its value-types half — the file itself is deleted
2026-11-22, below). `Font` and `Bitmap` are done the
same way: `display/{font,bitmap}.cpp` and the font and bitmap halves of
`binding/tables.cpp` are gone, their objects, typed data, allocators, free
functions, colours/state and methods are `crates/susanoo-ruby/src/{font,bitmap}.rs`
with `crates/susanoo-app/src/{font,bitmap}_host.rs`, and `display/{font,bitmap}.h`
are stateless facades. C++ (`src` + `binding`, `.cpp` and `.h`) 23 973 → 15 165 → 13 137
lines (the disposable state's move took `util/intrulist.h` with it, 147,
`Plane`'s deletion 73 more net, `Sprite`'s 497, the two windows' 793, and
`Viewport`'s class 176 more; about 180 lines of Plane-specific code replaced by
the shared plan plumbing the next classes reuse), then to **12 416** lines on
2026-11-22, when `binding/tables.cpp` (568) was deleted, and to **9 497** when
`display/graphics.cpp` (1 044), `display/graphics.h` (113), `display/scene.h`
(104), the bitmap facade and its helpers (`display/{bitmap,surface,pixels,
rotate-rect}.h`) and `susanoo-host-ruby-scene.h` (147) went, and
`susanoo-host-graphics.h` (148) arrived; and to **8 576** on 2026-11-22 when the
shared state went — `sharedstate.cpp` (569) and `sharedstate.h` (79) deleted,
`display/font.h`'s two classes (177) and the `FileSystem` class of
`susanoo-engine-fs.h` (~150) with them, and `config.h`'s fields with the
`Config::read` mapping replaced by a stateless facade over the host's
resolution; and to **7 580** on 2026-11-22, when the entry point and the event
thread went — `main.cpp` (314), `eventthread.cpp` (279), `eventthread.h` (257)
and `susanoo-host-startup.h` (172) deleted, `startup_host.rs` owning the start
and the stop (below, "The start-up and the event thread, gone").
`display/` holds a `font.h` of one call, and the engine has **one** `.cpp`
file (`susanoo-host.cpp`, 803 lines): `binding/ruby-bootstrap.cpp` and its
whole directory went on 2026-11-22 (below, "The engine's own Ruby tables,
gone"). The Ruby bindings are Rust already
(`docs/ruby-bindings.md`); this is the rest: `runtime/mkxp-z/src` and the
~1 200 left in `binding/`, until there is no `.cpp` file in the engine at all.

**The script runner and the backtrace are Rust's too** (2026-11-22, below, "The
script runner"): `crates/susanoo-ruby/src/runner.rs` decodes `Scripts.rxdata`,
runs the sections, the preload/custom/postload scripts and the Reset loop, and
prints/shows the failed script's backtrace. **The VM's whole lifecycle is Rust's
as well** (2026-11-22, below, "The VM"): `crates/susanoo-ruby/src/vm.rs` is
`ruby_sysinit` through `ruby_cleanup`, reached through one host entry
(`MkxpzHostRuby::runVm`); the bootstrap lost `runRMXPScripts`, `runCustomScript`,
`runPostloadScripts`, `showExc`, `processReset`, `evalString`,
`kernelLoadDataInt` and its zlib dependency, then the VM block and
`mriBindingInit` too: 1 202 → **825** lines. **The event loop is Rust's**
(2026-11-22, below, "The event loop"): the dispatch loop, the queue of the
engine's own requests and the loop's state are
`crates/susanoo-app/src/event_loop.rs`, and `eventthread.cpp` keeps the
`RGSSThreadData` accessors the host's loop reaches the engine through (799 → 318
lines; its header 263 → 233, plus the 179-line `susanoo-host-event.h`). **The
sync state is Rust's too** (2026-11-22, below, "The sync state"): the
`SyncPoint`'s handshake, the five flags `RGSSThreadData` carried and the two
coalesced window-size messages are `crates/susanoo-app/src/sync_host.rs`, and
what C++ keeps is a handle and one table call per operation (318 → 211 lines;
its header 233 → 257 with the three handle types that replaced the
implementations, `susanoo-host-event.h` 179 → 171, and the 132-line
`susanoo-host-sync.h`). **The frame cycle is Rust's** (2026-11-22, below, "The
frame cycle"): the scene composite, the present and the freeze / transition /
fade frames are `crates/susanoo-app/src/frame_host.rs` behind the new
`susanoo-host-frame.h`, and `display/graphics.cpp` keeps only `Graphics`, the
thread plumbing and the movie shim (1 331 → 1 044 lines). C++ (`src` +
`binding`, `.cpp` and `.h`) is **11 504** lines: this step added the 95-line ABI
header and ~35 lines of declarations against ~290 lines of loops in
`graphics.cpp`, ~30 in `scene.h`, the C++ `Bitmap::updateAnimations` and the
whole 79-line `display/host-render.h`. What `binding/ruby-bootstrap.cpp`
still keeps is the `Graphics` half, the engine's own tables and the
`ScriptBinding` bridge.

## What has to be true at the end

- The engine is Rust: one crate family (`crates/susanoo-engine-*`) that the app
  links directly. `libmkxp-z.so`, `dlopen` and the `susanoo-host*.h` C ABI are
  gone; the seam between app and engine becomes ordinary Rust types.
- The Ruby VM is started from Rust (`crates/susanoo-ruby/src/vm.rs`, through
  `rb-sys` so the engine's own `ruby_options`/JIT flags and its cleanup order
  are kept), and every engine class is defined from Rust with `magnus`'s
  typed data, so the objects Ruby holds are Rust structs.
- What C++ still does today for the VM — `Terminate`/`Reset` as `throw`,
  `rb_thread_call_without_gvl`, the render lock — becomes a Rust `Result`, a
  channel and a `Mutex`.

## Order (forced by what uses what)

| wave | what moves | C++ that dies | why here |
|---|---|---|---|
| 1 | `etc/`: `Color`, `Tone`, `Rect`, `Table` | **done 2026-11-21**: `etc/etc.cpp`, `etc/table.{h,cpp}`, `rect-layout.h`, `serializable.h` deleted; the four are host objects held by pointer (`etc.h` keeps inline helpers). **The typed data, the allocators and the Marshal forms are Rust's too** (`crates/susanoo-ruby/src/typed.rs`, `crates/susanoo-app/src/values_host.rs`); `MkxpzEngineRuby` is down to the RGSS version and the exception classes, and `MkxpzHostTable`/`MkxpzHostData` are gone | `etc_host.rs` already owns their state; everything else holds them |
| 2 | `display/*` facades | `display/*.cpp`, `binding/scene-ruby.cpp`, `binding/{bitmap,font,graphics}-binding.cpp` | they become the same types `susanoo-scene` already has |
| 3 | `input/`, `eventthread` | **`input/` done 2026-11-21** (`input/`, `keybindings.cpp`, `input-ruby.cpp`, 1 306 lines: the Ruby table and frame object in `crates/susanoo-app/src/rgss_input.rs`, the name maps in `susanoo-input`); **the event loop done 2026-11-22** (below, "The event loop"): the dispatch loop, its queue and its state are `crates/susanoo-app/src/event_loop.rs`; **the sync state done 2026-11-22** (below, "The sync state"): the `SyncPoint`, the flags and the window-size messages are `crates/susanoo-app/src/sync_host.rs`; **the file itself is deleted 2026-11-22** (below, "The start-up and the event thread, gone"): the run is `startup_host.rs`'s and the two script calls are `ruby-bootstrap.cpp`'s | needed a Rust-owned VM and threads, and the loop's own state and queue |
| 4 | `filesystem/`, `net/`, `system/`, `audio/` | those files | thin over host tables already |
| 5 | `util/` (**`json-value`, `notifier`, `serializable` done**; **`intrulist.h` deleted 2026-11-22**) | `exception.h` (`throw` → `Result`), `datastream.h`, `notifier.h`, `disposable.h` (the executor only: its state is the host's), `boost-hash.h` (`json-value` done: Config keeps the host handle) | only dies once its C++ users are Rust |
| 6 | `binding/` SDK side and the entry point | `ruby-bootstrap.cpp`; **`main.cpp` deleted 2026-11-22** (the start-up is `startup_host.rs`), `sharedstate.cpp` before it | the VM becomes Rust's |
| 7 | the ABI | `susanoo-host*.h`, `susanoo-host.cpp`, `host-*.cpp` | last: it is the seam that let the waves happen |

## What is left (2026-11-22, C++ 7 580 lines in `src` + `binding`, two `.cpp`)

Order forced by who owns whom, so each step deletes the file it names:

1. ~~`binding/tables.cpp`~~ — **done 2026-11-22: the file is deleted.** What it
   still held went three ways. The engine's exception classes (`RbData`'s
   table, which `raiseRbExc` raised and `excToRbExc` mapped) and the whole Ruby
   side of the `Graphics` module are `crates/susanoo-ruby/src/exceptions.rs` and
   `graphics.rs`: `MkxpzHostRuby::defineExceptions` defines the classes where
   `mriBindingExecute` built its `RbData`, `MkxpzHostRuby::exception` answers
   them to the script loop's `Reset` check, and Rust raises from a
   `MkxpzRubyFailure` instead of a C++ `rb_exc_raise`. The engine's single call
   behind `Graphics` — the render lock, the GVL handover and the catch that
   used to re-raise — is `MkxpzEngineRubyGraphics::call`, one entry in
   `binding/ruby-bootstrap.cpp`; nothing throws across the ABI and nothing
   longjmps past a Rust frame. The three scene calls are
   `display/graphics.cpp`'s (`MkxpzEngineRubyScene`). `MkxpzRubyFailure`'s
   `classIndex` now carries the engine's `Exception::Type` and Rust maps it, so
   `RbData`, `getRbData`, `raiseRbExc`, `raiseDisposedAccess`, `excToRbExc`,
   `drop_gvl_guard`, `SharedState::bindingData` and `binding/binding-types.h`
   are gone, and `binding-util.h` is down to the Ruby version macros the
   bootstrap's guards read. The value classes' half was done 2026-11-21: the
   typed data, the allocators and the value tables are Rust's
   (`crates/susanoo-ruby/src/{typed,values}.rs`, the host's
   `values_host.rs`), and `MkxpzHostTable`/`MkxpzHostData` were deleted with
   their last callers. **The bitmap half is done 2026-11-21 too**: its typed
   data, allocator, free function, `dispose`/`disposed?` and every method are
   `crates/susanoo-ruby/src/bitmap.rs`'s, the objects are the host's bitmap
   store's, and `MkxpzEngineRubyBitmap` plus `susanoo-host-ruby-bitmap.h` are
   gone.
2. ~~`binding/scene-ruby.cpp`~~ (1 824) — **done 2026-11-22: the file is
   deleted** (its last part, the scene table, died with `binding/tables.cpp`
   above). The element classes. **`Plane`'s whole
   class is gone 2026-11-22** (below, "An element with no C++ object"): the
   class, its `PlanePrivate`, its typed data and allocator, every Plane case of
   `MkxpzEngineRubyScene` and `planeBindingInit` are deleted; the object is a
   record in `crates/susanoo-app/src/scene_host.rs` behind
   `crates/susanoo-ruby/src/plane.rs`, and the engine reaches it through the
   two kinds of plan entry. **`Sprite`'s is gone the same day**
   (below, "A second element with no C++ object"), the two sprites a movie
   plays with included, and **both `Window`s' the same day as well** (below,
   "The two Windows with no C++ object"): `windowBindingInit`,
   `windowVXBindingInit`, their typed data, allocators, private records, every
   switchboard case and the whole `drawWindowItems` path are deleted.
   **`Viewport`'s class is gone the same day too** (below, "Viewport with no
   C++ object"): its class, typed data, allocator, free function, every
   switchboard case, the scissor pair and the cascade's executor are deleted,
   and the record owns the scene its children register in. What is left in the
   file is the two tilemaps, the `ViewportElement` base and the scene loops.
   **The scene base is
   done 2026-11-21**: the member list, the geometry, the creation stamp, the
   registration and lifetime of the elements, the z/y/stamp order and the
   frame's composition plan are `susanoo-scene/src/{scene,element}.rs`; the
   facades hold two handles (`Scene::record`, `SceneElement::element`), ask the
   host for the plan and draw it themselves (`Scene::composite`), and
   `mkxpz_element_draw`, `pendingElementDraw`, `raiseElementDraw`, `Scene`'s
   destructor walk, `SceneElement::unlink`'s bookkeeping,
   `SharedState::genTimeStamp` and the `sceneRemove`/`sceneComposite` ABI
   entries are gone.
   **`Sprite`'s and `Plane`'s own step is done 2026-11-21** (below): the
   objects they point at, the frame gathered from them and the quads are the
   host's, their `draw()` is one call into `MkxpzHostScene::ownItems`, and no
   facade holds a `Bitmap *`, a `Rect *`, a `Color *` or a `Tone *` any more.
   **`Viewport`'s own step is done 2026-11-21 too**: the rectangle, colour and
   tone it points at, the geometry its rectangle feeds, the on-screen test and
   the effects are the host's (`susanoo-scene/src/viewport.rs`, `refs.rs`,
   `viewportSyncRect`/`viewportItems`), the `MkxpzViewportFrame` marshalling is
   gone, and `ox`/`oy` are one record call each. What its `composite` keeps is
   the `emptyFlash()` early return, the scissor push/pop around the children
   the engine draws and the RGSS1 child cascade's *executor*: the cascade
   disposes C++ objects and may raise in a C++ frame, so the loop stays; the
   list it walks and the order it walks in are the host's since 2026-11-22
   (`sceneCascadePlan`, below).
   **Both `Window`s are Rust objects outright since 2026-11-22** (below, "The
   two Windows with no C++ object"): their own state moved on 2026-11-21 (the
   windowskin, the contents, the cursor rectangle and (RGSS2/3) the tone are
   host references — `MKXPZ_SCENE_REF_WINDOWSKIN`/`_CONTENTS`/`_CURSOR_RECT`/
   `_TONE` — and the offscreen target the base is drawn through, whose id the
   host hands out and frees with the object), and the classes, typed data,
   allocators and methods followed, with `windowItems` deleted: a hosted
   record's frame is `describeHosted`, and the plan entry's flags name the part
   (0 the base, 1 the controls). The pixel referee is
   `tests/runner/cases/windows.rb`, whose baseline was taken before the move
   and is byte-identical after it; it is RGSS1 only — the runner's fixture is an
   XP game and a VX dump does not finish on the headless desktop, so the VX
   window is pinned by the crate's unit tests (`window_vx.rs`,
   `scene_host_tests.rs`) and the XP game's `window` golden, not by VX pixels.
   **An RGSS1 `Tilemap`'s own step is done 2026-11-21 as well** (below): its
   tileset, seven autotiles, map, priorities, flash data, colour and tone are
   the host's references, the per-layer frame is `tilemapItems` and the C++
   `draw()` is one call; the disposed-bitmap and change-count checks moved with
   it. The pixel referee is `tests/runner/cases/tilemap.rb`, whose baseline was
   taken before the move.
   **The disposable state is the host's since 2026-11-22** (below, "The
   disposable state and a viewport's cascade"): the flag, the registry
   `Graphics::reset` walks and the RGSS1 viewport child list with the plan its
   cascade follows are `susanoo-scene/src/{disposable,scene}.rs` and the
   `MkxpzHostScene` entries behind them; the C++ `Disposable` keeps the
   disposal sequence itself (it may `throw`, so it stays in C++ frames) and
   `ViewportElement` two forward calls. `util/intrulist.h` and everything that
   kept a list by hand are gone.
   **The VX tilemap's own step is done 2026-11-21 too**: its nine images (A1..A5,
   B..E), map_data, flags and flash_data are the host's references
   (`MKXPZ_SCENE_REF_VX_BITMAP_0..8`, `_FLAGS`), the atlas' texture is handed
   out by the host in `create` and freed in `destroy`, the prepared state —
   the disposed bitmaps and the changed ones — is `tilemap_vx::observe_bitmaps`
   and the two layers' frames are `tilemapVXItems`. `MkxpzTilemapVXFrame` is
   gone with its last caller, and so is `MkxpzHostScene::watches` (the RGSS3
   tilemap was the last facade that asked for subscriptions). What the facade
   keeps is the two scene elements (the ground at z 0, the tiles over the
   player at z 200), the per-frame `prepare` hook — which asks the bitmaps to be
   static, the one call that can raise — and the `BitmapArray` view. The pixel
   referee is the emulator run of `tests/game/make-vx.sh` (a VX dump does not
   finish on the headless desktop, as with the VX window); on the Rust side the
   crate's tests pin the same behaviour (`tilemap_vx.rs`, `scene_host_tests.rs`'s
   `tilemap_vx_frame`).
   **The file is gone 2026-11-22** (below, "The two Tilemaps with no C++
   object"): every element class is Rust's, `binding/scene-ruby.cpp` is deleted
   and with it the C++ `SceneElement`, `ViewportElement`, `Disposable` and
   `Flashable` bases; the scene's loops are `display/graphics.cpp`'s and the
   three calls the classes still make on the engine are that file's too
   (`MkxpzEngineRubyScene`: the screen's scene record, a viewport's, and a
   hosted element's disposal). This item is done.
   **`display/font.cpp` is already gone (2026-11-21)** and so is
   `display/bitmap.cpp` (285): `Font`'s and `Bitmap`'s objects, typed data,
   allocators, free functions and methods are the host's
   (`crates/susanoo-ruby/src/{font,bitmap}.rs`, `font_host.rs`,
   `bitmap_host.rs`), and `display/{font,bitmap}.h` are stateless facades for
   the calls the elements, `Graphics` and the bootstrap still make
   (`Bitmap` is the host bitmap's id and a `Surface` view; `Font` is an id).
3. `binding/ruby-bootstrap.cpp` (825) — **the script runner and the backtrace
   are done (2026-11-22)**, and so is **the VM (2026-11-22)**: `vm.rs` owns
   `ruby_sysinit`, the stack marker, `ruby_init`, `ruby_options` with the JIT
   flags, the encodings, `ARGV`, `$:` and `ruby_cleanup`, and
   `crates/susanoo-app/src/ruby_host.rs`'s `runVm` defines the classes and runs
   the runner between them. What is left in the file is the `Graphics` half
   (`MkxpzEngineRubyGraphics`), the engine's own tables
   (`MkxpzEngineRubyModule`, `MkxpzEngineRubyHost`) and the `ScriptBinding`
   bridge whose `Terminate`/`Reset` must stay C++ `throw`s.
4. ~~`src/eventthread.cpp`'s loop~~ — **done 2026-11-22 for the loop, and for
   the file's sync state; the file keeps its boundary** (below, "The event
   loop" and "The sync state"): the dispatch loop, the request queue and the
   loop's state are `crates/susanoo-app/src/event_loop.rs` over `MkxpzHostEvent`
   (`susanoo-host-event.h`), the `SyncPoint`, the flags and the window-size
   messages are `crates/susanoo-app/src/sync_host.rs` over `MkxpzHostSync`
   (`susanoo-host-sync.h`), and what stays in C++ is `RGSSThreadData` and the
   two accessors the host's loop calls. 799 → 318 → 211 lines, its header
   263 → 233 → 257 — and, once the shared state went (2026-11-22, below), 211 →
   279 with the current run and the two shutdown/reset checks, whose Ruby calls
   are `longjmp`s.
   **The file is gone 2026-11-22** (below, "The start-up and the event
   thread, gone"): the run's handles are the host's, the start-up hands them to
   the engine (`MkxpzEngineRun`) and the two script calls plus the message box
   moved to `binding/ruby-bootstrap.cpp`.
   **The frame loop is done too (2026-11-22, below, "The frame cycle")**:
   `display/graphics.cpp` lost its scene composite, its plan walk, the
   tilemap `prepare` loop, the present and the freeze / transition / fade
   frame bodies to `crates/susanoo-app/src/frame_host.rs`; what is left there
   is the `Graphics` facade (1 044), the thread plumbing and the movie shim.
   Still C++ along with it: `src/main.cpp` (301) and `src/sharedstate.cpp`
   (548) — one thread, its handshake with the window loop and the objects
   whose lifetime it needed. **`sharedstate.cpp` is gone (2026-11-22, below)**:
   the run and its lifetime are `shared_host.rs`, the configuration
   `config_host.rs`, the fonts `font_host.rs`.
5. `src/susanoo-host.cpp` (902) and the `susanoo-host*.h` tables — the ABI
   itself: the app links the engine crates directly.

## The scene base — done 2026-11-21

The first step of the `scene-ruby.cpp` wave: what a scene *is*, not what its
elements draw. Three crates and one facade pair:

- **`susanoo-scene/src/scene.rs`** owns a scene's record: the member list in
  insertion order, the geometry (rectangle and origin) its elements draw in,
  and the address of the engine's `Scene` facade it belongs to. `register`
  moves an element in (it leaves the scene it was in — a reparent is this same
  call), `detach` takes it out, `detach_members` empties a record that is about
  to go; all three write both sides of the one membership link. `order`,
  `Members::drawing_order` and `rects_intersect` are unchanged, so the
  z/y/stamp order is the same function it was.
- **`susanoo-scene/src/element.rs`** is one element's state: z, visibility,
  sprite y, creation stamp, its engine owner and the scene it is in.
- **`crates/susanoo-app/src/scene_host.rs`** is the ABI: it makes and frees the
  records, generates the creation stamp (`AtomicU32`, starting at 0 like
  `SharedState`'s counter did), writes the geometry, and answers the frame's
  plan. Every entry tolerates a null record.
- **In C++** `Scene` keeps the record handle and `SceneElement` its element
  handle, plus `getScene()`/`getSceneGeometry()` and the two loops the engine
  runs itself: `Scene::composite` asks for the plan and calls `draw()` on each
  owner; `Scene::notifyGeometryChange` asks for the members in insertion order
  and calls `onGeometryChange`. `Scene::Geometry` stays a value type (it is
  what reaches an element), but no scene or element stores one any more.

**Deleted with it**: `mkxpz_element_draw`, `pendingElementDraw` and
`raiseElementDraw` (the callback the old drawing loop needed), `Scene`'s
destructor walk over its members, `SceneElement`'s scene pointer and the
bookkeeping in `unlink()`, `SharedState::genTimeStamp` and its counter, and the
`sceneRemove`/`sceneComposite` entries of `MkxpzHostScene`. `elementCreate` lost
its stamp parameter; `elementDetach`, `elementScene`, `sceneGeometry`,
`sceneSetRect`, `sceneSetOrig` and `scenePlan` were added, and `sceneCreate`
takes the facade it belongs to.

**What this buys.** The exception rule is simpler, not just kept: the host no
longer calls into C++ at all in the scene path, so a `throw` from an element's
`draw()` unwinds through C++ frames to `MkxpzEngineRubyGraphics`' own
`GFX_GUARD_EXC`/`GRA_GUARDED` — caught after the GVL is back, where the old
`raiseRbExc` from inside the no-GVL region raised a Ruby exception without it.
(The geometry callback never needs one: every `onGeometryChange` override is an
assignment or a host call.)

**What the next wave depends on.** The element classes' bodies are what is left
in `binding/scene-ruby.cpp`, and none of them needs a new scene entry:

- `draw()`/`onGeometryChange` are still C++ per class; their state (a sprite's
  `sceneGeo`, a tilemap's) can read the host record instead of being pushed.
- The RGSS1 child cascade (`Viewport::rgss1Children`, `afterDispose`) is the
  viewport's; when `Viewport` moves it becomes the record's insertion order
  plus a disposal walk (the record is not ordered by z, so that order is
  available).
- `ScreenScene` (in `graphics.cpp`) is a `Scene` subclass that only uses
  `getGeometry`, `setGeometryRect` and `notifyGeometryChange`; it can become a
  Rust scene with the frame loop left in C++.
- The `MkxpzEngineRubyScene` switchboard reaches elements through
  `SceneElement::getScene()`/`getSceneGeometry()`, which are forwards to the
  record.

## A sprite's and a plane's own state — done 2026-11-21

The second step of the `scene-ruby.cpp` wave. The scene base moved *what a scene
is*; this moves what a `Sprite` and a `Plane` **are** and what they **draw**,
and it is the pattern the remaining element classes follow.

- **`susanoo-scene/src/refs.rs`** is the objects an element points at: the
  bitmap, the pattern, the source rectangle, the colour and the tone, as the
  engine's addresses (`MKXPZ_SCENE_REF_*`). Nothing in the crate dereferences
  one — they are the very handles the Ruby objects and the facade own, which is
  how a disposed bitmap stays attached and the frame skips it, exactly as C++
  did. It also carries [`Resolved`], what the host made of them for one frame:
  the bitmap's texture and size (or `None`), the rectangle's four ints, the
  colour and tone channels, whether a pattern shows, and the configuration's two
  smoothing choices. Plain values, so the frame is testable without a GPU.
- **`sprite.rs` / `plane.rs`** keep those references (`set_bitmap` has the C++
  rule: the same bitmap is no change, a disposed or absent one clears the
  element, a sprite takes the bitmap's whole rectangle as its source) and
  `Object::own_items` builds the frame from a [`Resolved`] and a flash state and
  describes it. What used to be two `draw()` bodies gathering nine numbers each
  is now one call in each facade.
- **`crates/susanoo-app/src/scene_host.rs`** answers it: `ref`/`setRef` for the
  handles (resolving a `Bitmap *` through the bitmap store — alive? size?
  texture? mega? — and a `Rect`/`Color`/`Tone` through the value objects), and
  `ownItems(object, flash, drawable)` for the frame. `Flashable` hands its
  handle over (`flashHandle()`), so the sprite's flash is read in the same place
  as its colour.
- **In C++** `SpritePrivate` and `PlanePrivate` hold the host handle and their
  `EtcTemps` (the objects a sprite the engine makes for itself draws with, until
  `initDynAttribs` gives Ruby its own) and nothing else: no `Bitmap *`, no
  `Rect *`. `draw()` is `SusanooHost::drawOwnFrame(host, flash, drawable)`, and
  the getters that stay (`getBitmap`, `getSrcRect`, ...) are one `ref` away.

**New ABI, appended**: `MkxpzHostScene::{ref, setRef, ownItems}`. Nothing was
reordered or changed, so the table's meaning for the kinds that have not moved
is what it was.

**Why this way.** A facade that keeps the *handle* but not the state is what
lets the next class move without touching the scene record, the drawing order,
the flash or the typed data. `Sprite`'s y/z/stamp order, its blend types, its
rectangle and the identity of its `src_rect`/`color`/`tone` objects are the same
objects and the same functions they were; `rbsurface` did not change and neither
did a pixel.

**The referee for it**: `tests/runner/cases/sprites.rb`, a new runner case that
draws sprites and planes and reads the frame back with
`Graphics.snap_to_bitmap` — geometry (position, `src_rect`, zoom around the
origin, mirror), the effects (opacity, blend types, colour, tone, flash, wave
strips, bush), the order (`z`, and RGSS1's creation order for equal z), disposal
(a disposed sprite, a sprite whose bitmap was disposed), a viewport's offset and
clip, and a plane's tiling with `ox`/`oy`/zoom/opacity. Twenty pixel facts, all
identical before and after the move.

## A Tilemap's own state (RGSS1) — done 2026-11-21

The last element class in `binding/scene-ruby.cpp` whose state the facade still
held. The host already computed the atlas, the tile geometry, the priorities and
the flashing tiles (`susanoo-scene/src/tilemap.rs`); what stayed in C++ was
**what the tilemap points at** and the gathering of each layer's frame — the
same shape a window had before its own step.

- **`refs.rs`** gained the eleven objects a tilemap points at — its tileset, the
  seven autotiles, the map, the priorities and the flash data
  (`MKXPZ_SCENE_REF_TILESET`, `_AUTOTILE_0`..`_AUTOTILE_6`, `_MAP_DATA`,
  `_FLASH_DATA`, `_PRIORITIES`). The colour and tone reuse the Sprite slots; a
  bitmap slot has the same `nullOrDisposed` rule as a sprite's, and a table slot
  is a plain handle.
- **`tilemap.rs`** keeps them and gained `BitmapSlot`: the address each bitmap
  slot names and its pixel change counter (`Bitmap::changeCount`). A different
  address (replaced, or let go because it was disposed) or a different counter
  at the next prepare is what the C++'s `tilesetSeen`/`autotilesSeen` compared,
  and it rebuilds the atlas. The atlas' texture is the object's too (handed out
  at `create`, freed at `destroy`, like a window's target).
- **`scene_host.rs`** gathers the frame (`tilemap_frame`): the tileset as a
  texture and size, or as RGBA rows when it is a "mega" bitmap; the seven
  autotiles (a CPU-only one is skipped, as the C++ did); the three tables; the
  geometry of the scene the tilemap sits in (`GroundLayer::onGeometryChange`
  now pushes it to the object) and the configuration's
  `framebufferScalingFactor`; the colour and tone channels. `tilemapItems`
  describes one layer from it; `prepare(object, NULL)` drops the bitmaps
  disposed since the last frame, records the rest's slots and prepares.
- **In C++** `TilemapPrivate` keeps the host handle, its scene elements (the
  ground at z 0 and one `ZLayer` per layer) and nothing else: no `Bitmap *`, no
  `Table *`, no atlas id, no geometry, no `unsigned seen` counters. The
  attributes are one `ref`/`set` away. **What stayed is
  `ensureStaticBitmaps`**: the guard refuses an animated tileset or autotile
  with an engine exception, and only C++ frames may unwind it (the host gathers
  the frame and cannot raise), so it runs just before `prepare(host, NULL)` —
  the same place, and the same refusal, as before.

**New ABI, appended**: `MkxpzHostScene::tilemapItems`, the eleven references,
and `drawTilemapItems` next to `drawOwnFrame`/`drawWindowItems`; `prepare`'s
`frame` is NULL for an RGSS1 tilemap. **Deleted**: `MkxpzTilemapFrame` (with its
`fillFrame`), `dropDisposedBitmaps`, `touchChangedBitmaps`, the `touch`/
`subscriptions` pair (the host notices both itself) and the facade's atlas
allocation. Nothing was reordered.

**The referee for it**: `tests/runner/cases/tilemap.rb`, a runner case that
draws an RGSS1 tilemap and reads the frame back with
`Graphics.snap_to_bitmap` — tiles at 32 px steps, a tile written to the map
after the first frame, an autotile's four quarters, an animated autotile
stepping once per 15 updates, a priority's z-layer between two sprites,
`flash_data`'s additive pulse, `ox`/`oy`, opacity, colour, tone, blend types, a
tileset painted after it was attached (the change counter), a replaced tileset,
a disposed tileset and a disposed autotile (the stale atlas region the C++
left, kept as it was), hidden and disposed tilemaps, and a viewport's offset and
clip. Its baseline was taken **before** the move and the move left all
eighteen facts byte-identical; the XP test game's `tilemap` and `tilemap_mega`
goldens (the latter a tileset taller than any texture, i.e. the CPU-rows path)
also come out at 0 differing pixels on the desktop.

## The disposable state and a viewport's cascade — done 2026-11-22

The lifetime step of the `scene-ruby.cpp` wave, after the scene base and the
element classes' own state. The scene base moved *what a scene is*, the element
steps moved *what an element points at and draws*; this moves *what a disposed
element is* — the state every element class shares, and the one list that
outlives a class: RGSS1's viewport children.

- **`susanoo-scene/src/disposable.rs`** is the engine's `Disposable` state: a
  record per live element with the engine object's `Disposable *` address and
  the `disposed` flag (an `AtomicBool`, because a frame's visibility test reads
  it outside the graphics lock), and a `Registry` of the live ones in creation
  order with `insert`, `remove` and `owners`. That registry is `Graphics`'s
  `IntruList<Disposable> dispList` without the intrusive links: a disposed
  element stays registered until it is destroyed (a second `dispose()` is still
  a no-op), and `owners` is what `Graphics::reset` walks.
- **`susanoo-scene/src/scene.rs`** gained the *second* list every scene record
  has: the RGSS1 children, in the order they joined. `join_child` takes an
  element out of the list it was in (a `viewport=` reparent is leave + join) and
  appends it; `leave_child` removes it and clears both sides; `detach_children`
  empties a record that is about to go, so a child that outlives its viewport
  never names it. `Element` gained the other half of that link (`child_of`).
  The list is *not* the member list and *not* draw order, and it has to be
  separate: a window re-inserts its controls element into the same scene
  (`Window::onViewportChange`) without re-joining it, so the join order and the
  member order genuinely diverge; equally, a viewport disposes its children in
  join order whatever their z.
- **`crates/susanoo-app/src/scene_host.rs`** answers it through appended
  `MkxpzHostScene` entries: `disposableCreate`/`Destroy`/`Disposed`/
  `MarkDisposed`/`disposables` (one process-wide `Registry`, because the
  engine's list was process-wide) and `elementJoinChild`/`elementLeaveChild`/
  `sceneCascadePlan`. `sceneDestroy` now clears the children's links as well,
  and `elementDestroy` leaves the child list before it frees the record.
- **In C++** `Disposable` keeps one handle and the disposal *sequence*, because
  that is what may not leave C++: `releaseResources()` and `afterDispose()` are
  the element's own virtuals, the sequence runs under `GFX_LOCK`, and a `throw`
  from them unwinds through C++ frames only. The flag it tests and sets and the
  list `Graphics::reset` walks are the host calls above.
  `ViewportElement::joinViewport`/`leaveViewport` are one host call each (and
  `leaveViewport` no longer dereferences `m_viewport`: the record owns the link
  and clears it when it goes), and `Viewport::afterDispose` asks for the plan
  (`sceneCascadePlan`) and disposes it itself — the cascade therefore *still*
  runs in C++ frames, which is exactly why it was allowed to move at all.

**Deleted with it**: `Disposable`'s `bool disposed` and `IntruListLink`,
`Graphics`'s `dispList`, `addDisposable`, `remDisposable` and the intrusive loop
in `Graphics::reset`, `Viewport`'s `rgss1Children` vector and `ViewportElement`'s
`inRgss1Children` flag, `Viewport`'s unused `IntruListLink<Scene> sceneLink`
(three constructor initialisers), the file-local `ownersFrom` helper (it is
`hostOwners` in `display/scene.h` now, next to `hostSetGeometry`) and
`util/intrulist.h`, which had no other user.

**What this buys.** The disposable path is now the same shape the Bitmap wave
gave `Bitmap`: the object's lifetime state is the host's, the engine keeps the
code that must run in its own frames. It also removes the reason the RGSS1
cascade was said to be stuck: what it needed was a *plan* instead of a C++
vector, and the plan is a host call like `scenePlan`. A `throw` from a child's
disposal still unwinds through the C++ loop that called it.

**The referee for it**: `tests/runner/cases/dispose.rb`, a runner case with no
drawing and no callbacks. It pins the flag (`disposed?`), the cascade (a
viewport disposes the Sprite, Plane and Window it holds), a child that left its
viewport (`viewport = nil`) surviving it, a child moved to a second viewport
going with the second one only, `dispose` twice, a child disposed after its
viewport, `Sprite.allocate.disposed?`, and — after a `Reset` — that
`Graphics::reset` disposes every live element whichever scene it is in (the
registry). The first nine facts were recorded with the C++ engine before the
move and are byte-identical after it; the three `dispose.reset.*` facts were
added with it, to pin the registry the C++ kept as an intrusive list.

**What the next step depends on.** The plan now carries what each entry is (see
below), so the blocker is gone: `Plane` was the first class to use it, and the
other six need the same three pieces — their methods moved to
`crates/susanoo-ruby`, their object and element record moved to
`crates/susanoo-app/src/scene_host.rs` behind a trait like `PlaneObjects`, and
no C++ `draw()` left for the engine to call. Each also brings one thing a plane
does not have: a sprite's flash and window parts, a window's second element, a
tilemap's several elements per object (`layers`). The viewport and the screen
keep their C++ `Scene`/`Scene`-scissor half until the engine's frames are
Rust's.

## An element with no C++ object — `Plane`, done 2026-11-22

The step that deletes `Plane` from `scene-ruby.cpp`. It needed one design
decision before any code could move: the frame's composition plan used to hand
the engine a list of `void *` **owners**, and `Scene::composite` cast each to
`SceneElement *` and called its virtual `draw()`. An element whose object is
Rust's has no such pointer to call.

**The design: every list the engine walks is a list of entries.** A
`MkxpzSceneEntry` (`susanoo-host.h`) is `{owner, kind, flags}`:

- `MKXPZ_SCENE_ENTRY_FACADE` (0): `owner` is the C++ facade's subobject — the
  `SceneElement` or `Disposable *` the engine casts back and never dereferences
  in the host — and the engine calls its own virtual (`draw`,
  `onGeometryChange`, `dispose`), as before;
- `MKXPZ_SCENE_ENTRY_HOST` (1): `owner` is a Rust-owned element's host record,
  and the engine asks the host instead (`describeHosted`, `setHostedGeometry`,
  `disposeHosted`);
- `flags` carries `MKXPZ_SCENE_ENTRY_DRAWABLE` in a plan entry of the host kind:
  the element is visible (the plan only holds visible ones) *and* the scene's
  own element — a viewport's — is visible. That is the
  `!viewport || viewport->getVisible()` the C++ `Plane::draw` read, decided in
  `scene_plan` from a new `Scene::set_element` link rather than from the facade.
  A facade entry has no flags: its `draw()` decides for itself.

The four lists that were `void *` owners are entries now: `sceneMembers`,
`scenePlan`, `sceneCascadePlan` and `disposables`. `disposables` hands back only
the *live* records (the disposed ones are what `Graphics::reset` skipped anyway),
so the engine asks again after each disposal and takes the first entry — the
same fresh-answer loop it had, with the filtering where the flag lives.

**Where `Plane` lives now.** A Ruby `Plane` holds one host record in its typed
data (`crates/susanoo-ruby/src/plane.rs` owns the `rb_data_type_t`, the
allocator and the free function, as `Font` and `Bitmap` do). The record
(`crates/susanoo-app/src/scene_host.rs`'s `Hosted`) holds what `PlanePrivate`,
`SceneElement` and `Disposable` held together:

- the scene object (`susanoo_scene::plane::Plane`, its bitmap, colour and tone
  references and its geometry) — `Option`, because a disposal frees it;
- the element record (`Element::hosted`), whose owner is the record's own
  address, plus the scene membership and the RGSS1 child link;
- the disposable record, registered in the process-wide registry (with kind
  `HOST`, so `Graphics::reset` and a viewport's cascade reach it).

`susanoo_ruby::plane::PlaneObjects` is the trait the Ruby methods call (`create`,
`dispose`, `destroy`, `disposed`, `get`/`set`, `set_bitmap`, `reference`,
`set_reference`, `set_value`, `set_viewport`); `crates/susanoo-app/src/
scene_host.rs` implements it over that record (`HOST_PLANES`, installed from
`engine.rs` as the bitmap store and the value objects are). The engine's side
is three appended calls in `MkxpzEngineRubyScene` (`susanoo-host-ruby-scene.h`):
`screenScene` and `viewportScene` (the record an element with no viewport, or
with one, registers in) and `disposeHosted` (a disposal under `GFX_LOCK`, as
`Disposable::dispose` did it). `Plane#dispose` and the free function go through
that one, so what the host frees — including a texture id, for a kind that has
one — cannot race a frame.

**Deleted from C++**: the `Plane` class and `PlanePrivate` (133 lines), `DEF_TYPE
(Plane)` and `DECL_TYPE(Plane)`, `allocPlane`, the `Plane` cases of `typeOf`,
`disposableOf`, `destroy`, `alloc`, `create`, `initAttribs`, `getInt`, `setInt`,
`getFloat`, `setFloat`, `getBool`, `setBool`, `getObject`, `setObject` and
`setValue`, `planeBindingInit` (the class is `plane::define_class`'s now, made
where `defineRubyClasses` runs), and the two `#define PlaneType` spellings. The
only thing the engine still names is the record the plan hands it.

**What did not move, and why.** The scene record and its geometry, the
`SceneElement`/`ViewportElement` facades of the other six classes, the scissor
pair and the cascade's *executor* stay in C++ — they are the engine's frames,
and a Rust frame between a C++ `throw` and its handler is undefined behaviour.
`Plane`'s methods only call the host, and the host calls that may not return
normally abort; the Ruby checks (`check_argc`, the coercions, the disposal
message) are Rust's, as in the other ported classes.

**Verification.** The Rust gates (fmt, clippy `-D warnings`, 1 187 tests — 8 of
them new: the reference namespace, the mixed plan, the hosted record's
disposal/destruction, the geometry push, the two lists), the desktop engine,
`tests/rbsurface/check.sh` unchanged at 1 036 lines, and
`tests/runner/check.sh` unchanged at 15 cases — including `sprites.rb`'s four
plane pixel facts and `dispose.rb`'s cascade/reset facts. A manual probe (not
committed) confirmed what the runner cannot: a plane inside a viewport is
clipped by it, `viewport=` moves it without disposing either viewport,
disposing the *new* viewport cascades to it, a disposed plane is not disposed
twice, and a `Reset` disposes a live one (setting a property afterwards raises
`RGSSError: disposed plane`).

## A second element with no C++ object — `Sprite`, done 2026-11-22

The second class off the `MkxpzEngineRubyScene` switchboard, and the one that
closed the last exception in it: `Sprite` had a C++ facade (`showEngineSprite`)
that `graphics.cpp` used for the two sprites a movie plays with, so moving the
class meant moving those too — through the same host code, never a second
implementation of a sprite.

**Where `Sprite` lives now.** `crates/susanoo-ruby/src/sprite.rs` owns the
`rb_data_type_t`, the allocator and the free function, the class and all its
methods (as `plane.rs` does), over the `susanoo_ruby::sprite::SpriteObjects`
trait, whose implementation is `crates/susanoo-app/src/scene_host.rs`'s
`HostSprites`. The record there is the same `Hosted` a plane has, with two
fields a sprite adds:

- the **flash** (`Flash`, `susanoo-scene/src/flashable.rs`): the C++ `Sprite`
  *was* a `Flashable`, so `flash`, `update` and the frame's flash face are the
  record's now, and `describe_hosted` reads the face from it instead of
  passing an empty one;
- the **`EtcTemps`**: the `src_rect`, `Color` and `Tone` an engine-made sprite
  draws with (`hosted_create` makes them through `Values::make`, as
  `SpritePrivate`'s `EtcTemps` did with `rectNew()`/`colorNew()`/`toneNew()`),
  released with the disposal.

`hosted_set`/`hosted_get` learned the sprite's own property namespace
(`MKXPZ_SPRITE_*`, mapped from the Ruby `MKXPZ_RUBY_SCENE_PROP_*` numbers) and
the one attribute a plane has no use for: `y=` also writes the element record's
sprite y (`MKXPZ_SPRITE_SORT_Y`, RGSS2 and later), which is the RGSS1/RGSS2
tie-break the C++ `setY` pushed. `width` and `height` read the source
rectangle's size through the value objects. The bitmap rule
(`nullOrDisposed`, and a sprite's source rectangle taking the bitmap's whole
rectangle) is one helper now, `set_bitmap_reference`, shared by the engine's
`setReference` and the Rust class's `bitmap=`.

**The movie's sprites.** `MkxpzHostScene` gained two appended entries,
`engineSprite` and `freeEngineSprite`: the first makes a hosted `Sprite` in the
screen's scene with a bitmap, zoom, position and z — what
`showEngineSprite` made with a C++ `Sprite` — and the second disposes and
releases it under the graphics lock, what `delete sprite` did. `graphics.cpp`
keeps its two calls and no longer names a sprite class; there is one `Sprite`
in the tree.

**Deleted from C++**: the `Sprite` class, `SpritePrivate` and `EtcTemps` use
(~240 lines), `DEF_TYPE(Sprite)`/`DECL_TYPE(Sprite)`/`#define SpriteType`,
`allocSprite`, `spriteBindingInit`, `showEngineSprite`/`hideEngineSprite`, every
Sprite case of `typeOf`, `disposableOf`, `destroy`, `alloc`, `create`,
`initAttribs`, `getInt`, `setInt`, `getBool`, `setBool`, `getObject`,
`setObject`, `setValue`, `update`, `flash`, `width` and `height`, and — with
their last caller — the switchboard's `getFloat`, `setFloat`, `width` and
`height` entries themselves, plus `scene::prop`'s float helpers in
`crates/susanoo-ruby/src/scene.rs`. `binding/scene-ruby.cpp` is 3 279 → 2 782
lines. The scene base, `Viewport`'s and `Window`'s facades and the cascade's
executor stay where they were.

**One ordering constraint found on the way**: RGSS1's `module RPG` (evaluated by
`crates/susanoo-ruby/src/engine_module.rs`) subclasses `::Sprite` while it is
evaluated (`class Sprite < ::Sprite`), which is why the engine's own
`mriBindingInit` defined the class before `defineRubyClasses` ran. `define` now
calls `scene::define` before `engine_module::define`, in that same place.

**Verification.** The Rust gates (fmt, clippy `-D warnings`, 1 194 tests — the
new ones are the sprite's typed data, the y the element orders by in RGSS2 and
its absence in RGSS1, the movie sprite's plan entry/geometry/temps and its
disposal, the flash, and the source rectangle's size). `tests/runner/check.sh`
unchanged at 15 cases (`sprites.rb`'s twenty pixel facts byte-identical),
`tests/rbsurface/check.sh` unchanged (the whole Ruby surface), and the XP test
game on the desktop: `SANITY: DONE 37 ok, 0 failed`, the `movie` step included.

## The two Windows with no C++ object — `Window` and `WindowVX`, done 2026-11-22

The step that deletes `binding/scene-ruby.cpp`'s Window halves. Both classes
were already facades over the host's objects; this moves their *classes* — the
`rb_data_type_t`, the allocator, the free function, the constructor and every
attribute and method — to `crates/susanoo-ruby/src/{window,window_vx}.rs`, over
one `HostWindows` record in `crates/susanoo-app/src/scene_host.rs`. RGSS1's and
RGSS2/3's windows are one record and one trait, because they are one shape; the
`kind` they are made with says which attributes the object has.

**The design question this wave had to answer: an object with two elements.**
An RGSS1 window is the base at z and the controls at z + 2 — two
`SceneElement`s in the C++, each with its own creation stamp and each joining
its viewport's RGSS1 child list. The record therefore holds *two* element
records (`Hosted::controls: Option<Box<Element>>`, `None` for every other
kind), both `HOST` entries of the same owner, and the plan had to say which
piece an entry draws: an entry's `flags` now carry, from
`MKXPZ_SCENE_ENTRY_PART_SHIFT` up, the element's part (`PART_BASE` 0,
`PART_CONTROLS` 1), and `describeHosted(owner, flags, count)` reads the part
and calls the object's window frame with it. A one-element object's flags stay
`MKXPZ_SCENE_ENTRY_DRAWABLE` or 0, exactly as before, so the sprite, plane and
viewport entries did not change meaning.

**What the record does with the two elements.** `z=` writes both (the controls
follow at + 2), `visible=` sets both, `viewport=` moves both between the scene
and the RGSS1 child list in one call (the C++ `onViewportChange` re-inserted the
controls into the window's scene), a geometry change is pushed for both (the
same six numbers, idempotent), and both a disposal and the record's own release
take *both* out of every list — a viewport's cascade may dispose the record
twice (once per child entry) and the second call is a no-op, so nothing is left
naming a dead scene or an orphaned element.

**What else moved.** `hosted_create` learned the windows' defaults (`DEF_Z` 100
and `DEF_SPRITE_Y` `INT_MAX` for RGSS3, 0 before), the offscreen target of the
base (the id the deleted `create` handed out) and the value objects the window
draws with until Ruby wraps its own (`EtcTemps`: the cursor rectangle, and the
tone in RGSS2/3). `hosted_set`/`hosted_get` learned the windows' property
namespace (`MKXPZ_WINDOW_*`, `MKXPZ_WINDOWVX_*`, mapped by name from the Ruby
`MKXPZ_RUBY_SCENE_PROP_*` numbers, since the two enums diverge), and
`hosted_set_value` learned `cursor_rect=` (`rectAssign` into the window's own
`Rect`, so the object Ruby holds keeps its identity). `describeHosted` describes
a window's part from `window_face` — the windowskin and contents textures and
sizes, the cursor rectangle and the tone — instead of a sprite's or plane's
frame. A window's frame is described whatever the `DRAWABLE` flag says: the C++
`Window::draw` never read the viewport's visibility, so hiding a viewport must
not start hiding windows.

**Deleted from C++**: the `Window` and `WindowVX` classes, `WindowPrivate`,
`WindowVXPrivate`, their `WindowControls`/`AboveLayer`-style sub-elements, every
window method, `DEF_TYPE(Window)`/`DEF_TYPE_CUSTOMNAME(WindowVX, "Window")`,
`DECL_TYPE(Window)`/`#define WindowType`, `allocWindow`/`allocWindowVX`,
`windowBindingInit`/`windowVXBindingInit`, every Window and WindowVX case of
`typeOf`, `disposableOf`, `destroy`, `alloc`, `create`, `initAttribs`, `getInt`,
`setInt`, `getBool`, `setBool`, `getObject`, `setObject`, `setValue`, `update`,
`moveWindow`, `open` and `closed`, `drawWindowItems` and the
`MkxpzHostScene::windowItems` entry it called (a hosted window is described
through `describeHosted`), and `MkxpzEngineRubyScene::moveWindow`/`open`/
`closed` with their last caller. `binding/scene-ruby.cpp` is 2 782 → 2 000 lines
(C++ 16 140 → 15 347); `scene::define_allocator`'s Window arms are
`unreachable!` like Sprite's and Plane's.

**One bug found on the way, and fixed**: `hosted_set` handled `y=` for the
sprite sort-y and returned for *every* kind, so a window's `y=` was swallowed
(a window drew at y 0 in the first desktop run). A plane has no `y`, so nothing
before this wave could see it; the fix returns only for a sprite and lets the
other kinds fall through to their own property map. `windows.rb` caught it
(`window.base` and `window.viewport`).

**Verification.** The Rust gates (fmt, clippy `-D warnings`, 1 204 tests — the
new ones are the two elements and their parts, `z`/`visible` reaching both, an
RGSS3 window's single element at z 100, a reparent that moves both elements and
a disposal that leaves no orphan, a hidden viewport leaving a window in the plan
without the drawable flag, the null-record answers, and the two typed-data
types). `tests/runner/check.sh` unchanged at 15 cases — `windows.rb`'s
seventeen pixel facts and `dispose.rb`'s cascade byte-identical — and
`tests/rbsurface/check.sh` unchanged at 1 036 lines. The XP test game on the
desktop: `SANITY: DONE 37 ok, 0 failed`, engine exit 0; its `window` golden is
pixel-identical to `tests/golden/xp/window.png`, and so are `tilemap`,
`tilemap_mega` and `viewport`. RGSS3's window was checked with a short-lived
RGSS3 fixture (not committed, 20 s timeout): `Window.new(4,5,160,96)` gives
z 100 and openness 255, `move`/`padding`/`arrows_visible`/`tone`/`cursor_rect`
round-trip, `viewport=` takes a viewport, and a property after `dispose` raises
`RGSSError: disposed window`. The VX test game itself was not run: it does not
finish headless (see `tests/game/README.md`).

## Viewport with no C++ object — done 2026-11-22

The class that is a scene and an element at once. Before this wave
`ViewportPrivate` held the host object, and `Viewport`'s `composite` kept the
three things the host could not: the scissor push/pop around the children, the
`emptyFlash()` early return, and the RGSS1 cascade's executor. Its own state
(rectangle, colour, tone, geometry, effects) was already the host's.

**Where it lives now.** A Ruby `Viewport` holds one `Hosted` record
(`crates/susanoo-app/src/scene_host.rs`) behind `crates/susanoo-ruby/src/
viewport.rs`'s class and methods, over `ViewportObjects`. The record is the one
a plane, a sprite and a window have — object, element, disposable, flash — plus
one field: the **scene record it owns** (`Hosted::scene`), which is the scene
its children register in. Creating it sets that scene's rectangle from the
constructor's box (or the screen's size for RGSS3's no-argument form), names the
viewport's own element as the scene's `element` (so a hosted member's plan entry
knows whether its viewport is visible), registers the element in the screen's
scene, and pushes the screen's geometry to the object, exactly the sequence
`initViewport` ran. `HostViewports::rect` answers the rectangle its `rect`
object is made with; `initialize` makes the three value objects, wraps them for
Ruby and points the record at them, as `initDynAttribs` did.

**The nested composite.** A plan entry that is a hosted viewport (`hostedScene`
answers its scene record) is drawn by `Scene`'s plan loop itself
(`drawViewportRecord`): it first calls `hostedViewportSync` — the `rect` object
compared with the scene record, and an `ox=`/`oy=` the record took since the
last frame — and notifies the record's members when the geometry moved; then it
asks `hostedViewportItems` for the clip, the hiding-flash flag and the effect
items (the model's `Viewport::composition`/`describe`, both read from one
frame), draws nothing but the effects when a flash hides everything, and
otherwise pushes the clip, draws the viewport's own plan recursively, draws the
effects over it and pops the clip. The clip stack, the plan order and the
effects' order are the ones `Viewport::composite` had.

**The cascade.** `SceneRuby::disposeHosted` no longer calls the host directly:
`SusanooHost::disposeHostedElement` walks the viewport's child plan in the
engine's C++ frames (a hosted child is disposed recursively; a facade element
that is not disposable — a tilemap's layers — only leaves the list) and then
disposes the record through the host. `Graphics::reset` calls it too. The walk
may throw (a C++ child's disposal), so the scene-table entry catches the
`Exception`, fills a `MkxpzRubyFailure` and Rust raises it — a `Viewport#dispose`
from a Rust frame never has an exception unwind through it. A record collected
by the GC is disposed the same way; a refusal there terminates, as a throwing
C++ destructor did.

**Reparenting and the remaining tilemaps.** A `ViewportElement` now keeps the
viewport's host record (`void *m_viewport`), not a `Viewport *`: it registers in
the record's scene (`hostedScene`), joins its child list, and `viewport=`
moves it to the new record's scene and list. `scene::viewport_scene` (the call
`Plane`, `Sprite`, `Window` and both tilemaps use for `viewport=`) answers the
same record. Nothing dereferences the viewport, so a child that outlives a
destroyed viewport (a disposed viewport's element, collected later) has only
links the scene record already cleared.

**Deleted from C++**: the `Viewport` class and `ViewportPrivate`, its
constructors, `initViewport`/`initDynAttribs`, every method and case of
`MkxpzEngineRubyScene`, `DEF_TYPE(Viewport)`, `allocViewport`,
`viewportBindingInit`, `viewportSyncRect`/`viewportItems` of `MkxpzHostScene`
and `sceneSetElement` (its only caller was the C++ viewport). Appended:
`hostedScene`, `hostedViewportSync` and `hostedViewportItems`. The engine asks
the host for `Viewport`'s typed data (`MKXPZ_RUBY_VIEWPORT`, a new
`valueDataType` number) because a `viewport=` argument is still checked
against the class. `binding/scene-ruby.cpp` is 2 000 → 1 824 lines.

**The referee for it**: `tests/runner/cases/viewport.rb`, a new durable probe
whose baseline was taken with the C++-owned viewport before this wave and is
byte-identical after it: the clip at a viewport's edges, `ox`/`oy`, `rect.set`
in place, colour, tone, grey, a hiding flash, the z order of the screen's plan,
hiding, `viewport=` between two viewports, the cascade and a child disposed
after its viewport. `tests/runner/check.sh` is unchanged at 16 cases,
`tests/rbsurface/check.sh` at 1 036 lines, the XP test game on the desktop is
`SANITY: DONE 37 ok, 0 failed` (exit 0), and the Rust gates are green.

## The two Tilemaps with no C++ object — RGSS1's and RGSS2/3's, done 2026-11-22

The last two display classes, and the step that deletes
`binding/scene-ruby.cpp`. Both tilemaps' own state had already moved (the
references, the atlas, the per-layer frame, the disposable record); what stayed
in C++ was their `Tilemap` class with its typed data and allocator, the
`Autotiles`/`BitmapArray` views, the two or twenty-two `ViewportElement`s a
tilemap draws through, the `prepare` hook's registration and the
`MkxpzEngineRubyScene` switchboard. All of it is Rust's now:

- `crates/susanoo-ruby/src/tilemap.rs` holds RGSS1's `Tilemap`, the
  `TilemapAutotiles` view and the trait both tilemaps use
  (`TilemapObjects`: `create`, `destroy`, `disposed`, `set`/`get`,
  `reference`/`set_reference`, `set_value`, `set_viewport`, `update`,
  `set_bitmap_at`), and `tilemap_vx.rs` holds RGSS2/3's `Tilemap` and
  the nested `BitmapArray`, with typed data of its own. The views' typed data
  carries the tilemap's record — a view *names* the element that owns the slots,
  as the C++ `Autotiles`/`BitmapArray` were `RUBY_TYPED_NEVER_FREE` — and
  `initialize` clears the old view's record before it replaces the tilemap.
- `crates/susanoo-app/src/scene_host.rs` gives both kinds one `Hosted` record
  (`HostTilemaps`): the ground is the record's `element`, and
  `Hosted::layers` holds one element per further layer — 21 z-layers for RGSS1,
  the tiles over the player at z 200 for VX — each with its own creation stamp
  and its own part (`PART_LAYERS + slot`). That is the **window model**: one
  record, several elements, and a plan entry whose flags name the part. The
  prepare settles their z and visibility; an RGSS1 tilemap's `visible=` moves
  the ground and the layers that have quads (and answers the object's own flag),
  `viewport=` moves every element between the scene and the RGSS1 child list.
- **The prepare.** `Hosted::layers` is not enough for a frame: the atlas and
  the quads are rebuilt once per frame from the objects the tilemap points at.
  The record is registered in a process-wide list in creation order
  (`prepared`), `display/graphics.cpp`'s `prepareTilemaps` walks it after
  `Bitmap::updateAnimations()` — the order `SharedState::prepareDraw` ran — and
  calls `prepareHosted` for each. That call makes the bitmaps static first (the
  one step that can refuse: an animated GIF would change the atlas every
  frame), writes the engine's message into the caller's buffer and answers 1, so
  `prepareTilemaps` raises the `MKXPError` the deleted C++ guard threw **in C++
  frames**; nothing unwinds through Rust. Then the atlas work goes to the
  renderer and the layers are settled (`updateActiveLayers`: which layer each
  draws, its `layer_z`, and which of them are shown).
- **What died with it.** The `Tilemap`/`TilemapVX`/`TilemapPrivate`/
  `TilemapVXPrivate` classes, their `GroundLayer`/`ZLayer`/`AboveLayer`
  elements, both `Autotiles`/`BitmapArray` proxies, `tilemapBindingInit`/
  `tilemapVXBindingInit`, every tilemap case of `MkxpzEngineRubyScene`, and the
  `drawTilemapItems`/`drawTilemapVXItems` helpers. With the tilemaps gone the
  C++ `SceneElement`, `ViewportElement` and `Disposable` have no subclass left,
  so they went too, and `Flashable` with them (every element that flashes is a
  host record); so did `binding/disposable-binding.h` and
  `src/util/disposable.h`. `MkxpzEngineRubyScene` is down to three calls
  (`screenScene`, `viewportScene`, `disposeHosted`) and lives in
  `binding/tables.cpp`; the scene's own loops — the screen's `Scene`, the nested
  viewport composite, the geometry notification — are `display/graphics.cpp`'s.
  `binding/scene-ruby.cpp` (1 824 lines) is deleted; C++ (`src` + `binding`,
  `.cpp` and `.h`) is 15 165 → 13 137 lines and the engine has **seven** `.cpp`
  files.
- **The cascade moved into the host.** With no C++ scene element left there is
  nothing a disposal could raise, so `Hosted`'s disposal now disposes a
  viewport's children itself, in join order (`hosted_dispose` recursing), and a
  tilemap's layers only leave the list — the C++ `dynamic_cast<Disposable *>`
  decided exactly that, and a tilemap inside a viewport must survive the
  viewport (`dispose.rb` and `viewport.rb` pin the rest). The engine's
  `disposeHosted` table entry only takes the graphics lock now.

**One bug found on the way**: the VX window's `bitmaps` view is nested
(`Tilemap::BitmapArray`), while RGSS1's `TilemapAutotiles` is top-level; the
first version of the view wrapper looked the class up at the top level and
`Tilemap.new.bitmaps` raised `NameError: uninitialized constant BitmapArray`.
The wrapper takes the class now, and the VM test covers it.

**Referees.** `tests/runner/check.sh` unchanged at 16 cases: `tilemap.rb`'s
eighteen pixel facts, `viewport.rb`'s thirteen and `dispose.rb`'s fourteen are
byte-identical. `tests/rbsurface/check.sh` unchanged at 1 036 lines. The Rust
gates are green (fmt, clippy `-D warnings`, 1 218 tests, `cargo deny`); the new
tests are the two kinds' element records and parts, the prepare settling and
hiding the layers, a refusal's message crossing the ABI, the two views' slot
arithmetic and the shared bitmap rule, `viewport=` moving all 22 elements, and a
viewport's cascade disposing a sprite while only unlinking a tilemap. The XP
test game on the desktop: `SANITY: DONE 37 ok, 0 failed`, engine exit 0, and its
`tilemap`, `tilemap_mega`, `viewport` and `window` goldens are pixel-identical to
`tests/golden/xp/` (the seven scenes that differ in that shadow-runner run —
`bitmap_ops`, `text`, `plane`, `sprite*`, `viewport_effects` — are not paths this
wave touched, and their referee is the device's present-mode run). The VX test
game was **not** run: it does not finish headless, as `tests/game/README.md` says;
the VX tilemap is pinned by the crate's unit tests (its record, layers, views
and prepare) and by the class surface in `vm.rs`, not by VX pixels.

## The script runner — done 2026-11-22

Step 3's first half: the runner and the backtrace, everything the bootstrap did
between the class definitions and `ruby_cleanup` (`runVm` now). It is
`crates/susanoo-ruby/src/runner.rs` now (614 lines with its unit tests): the
decode of `Scripts.rxdata` (`Marshal.load` through the existing Rust loader, one
zlib stream per section, a 0x1000-byte buffer that doubles), the section names,
the section loop with `topSelf.eval(source, nil, fname)`, the preload and custom
scripts, the `Reset` loop with `Audio.__reset__; Graphics.__reset__;`, and
`showExc` — the `Debug()` backtrace and the message box (`Script '<name>' line
<n>: <Class> occurred.`) whose name comes from the runner's own `fname` map.

**What the engine kept then**, and why it was C++: the VM
(`ruby_sysinit`/`ruby_init`/`ruby_options`, the encodings, `ARGV`, the load
paths, `ruby_cleanup`) and the `Graphics` half. The VM followed on
2026-11-22 (below, "The VM"); the `Graphics` half stays.

**The hook** at the time: two entries appended to `MkxpzHostRuby`
(`susanoo-host.h`) and one struct, `MkxpzRunnerScripts`: the configuration
`Config` holds (`game.scripts`, `customScript`, `useScriptNames`, the preload
and postload lists) as call-valid pointers, and `RGSSThreadData::rqTerm` as
`terminateRequested`. The strings belong to the engine and the runner copies
them. The `runScripts` entry was folded into `runVm` when the VM moved;
`runPostloadScripts` keeps the `MkxpzEngineRubyModule` entry `rgss_main`
already called — the entry stays the way Rust reaches the list, the loop is
Rust's.

**Deleted with it** (the file 1 202 → 924 lines): `topSelf`, `newStringUTF8`,
`evalArg`/`evalHelper`/`evalString`, `processReset`, `runCustomScript`,
`runPostloadScripts`, `BacktraceData`, `SCRIPT_SECTION_FMT`, `runRMXPScripts`,
`showExc`, `kernelLoadDataInt` and its `readWholeFile`, and the
`<zlib.h>`/`boost-hash.h`/`engine-util.h` includes. `kernelLoadDataInt` was the
last `DataStream` user in `binding/` reading a game file; the `open_read` entry
of `MkxpzEngineRubyHost` stays, because `FileInt`/`Marshal.load` use it.

**Behaviour reproduced quirk by quirk** (every fact in
`tests/runner/README.md`): the array `Marshal.load` returned is
`$RGSS_SCRIPTS` and its strings are UTF-8; `[3]` is written with
`rb_utf8_str_new_cstr` (so a NUL cuts it) and the tail elements are untouched;
an index and a name make the `__FILE__` (`"%03ld:%s"`, or `Section%03ld` /
`{%04ld}` with `useScriptNames` off); RGSS1's `self` is `nil`; preloads run
after the decode and before section 0 and a raise in one stops the run; a
`customScript` replaces all of it (no `$RGSS_SCRIPTS`); only the exact `Reset`
class loops and a successful pass leaves `$!` as the previous pass left it (the
`reset` case reads `"Reset"` from inside a later pass); `SystemExit` leaves the
loop silently; and a failure prints the backtrace through `Debug()` and then
hangs in the box, which `run.sh` still requires.

**What a game can see differently**, all outside the fixtures (the README lists
these as deliberately uncovered):

- **`$!`.** `magnus` is a Ruby `rescue`: it puts `errinfo` back to the value the
  protected call started with, where the C++ `rb_protect` left the raised
  exception in it. The runner sets `$!` itself after every failed eval, and
  `processReset` uses Ruby's `rb_eval_string_protect`, so the Reset loop and the
  `reset` fixture behave as before. This is the one place where a port cannot
  lean on the wrapper's own exception state.
- A section name over 511 bytes was a `snprintf` truncation followed by a
  buffer over-read (the C++ passed the untruncated length); it is truncated.
- An entry of `$RGSS_SCRIPTS` that is not an array, or a `[3]` that is not a
  String, was a NULL `RSTRING_PTR` in the C++; it is skipped.
- A zlib stream needing more than 1 GiB doubled until the allocator gave up in
  the C++; it is the "Error decoding script" message here.
- A `MkxpzRubyFailure` no longer carries an `RbData` index in the runner's path:
  nothing in the runner raises a C++ exception or a Ruby longjmp across Rust.

**Measured.** `tests/runner/check.sh`: **16 cases unchanged**, including the two
hang cases (`names_error`, `names_off_error`, which `run.sh` requires to time
out in the box) and the Reset case's 27 lines; `tests/rbsurface/check.sh`: 1 036
lines unchanged; `cargo nextest run -p susanoo-ruby`: 84 tests (3 new, the
section-name formats, the two-colon walk and the zlib loop); clippy
`-D warnings`, fmt; the desktop build; and the XP test game on the desktop under
a private Xvfb — `SANITY: DONE 37 ok, 0 failed`, engine exit 0, its `tilemap`,
`tilemap_mega`, `viewport` and `window` goldens pixel-identical, the seven
`docs/cpp-free.md` already names as shadow-runner differences unchanged. The VX
test game was not run (it does not finish headless); the VX section-name form
and `self` are covered by the unit tests and the shared code path, not by a VX
dump.

## The VM — done 2026-11-22

Step 3's second half, and the piece the bootstrap was named after: the VM's
whole lifecycle, `mriBindingExecute`'s body from `ruby_sysinit` to
`ruby_cleanup` and the `mriBindingInit` calls in between. It is
`crates/susanoo-ruby/src/vm.rs` plus `crates/susanoo-app/src/ruby_host.rs`'s
`runVm`; `binding/ruby-bootstrap.cpp` is **825** lines and keeps only
`ScriptBinding`'s `Terminate`/`Reset` (C++ `throw`s — a `longjmp`, so no Rust
frame may sit between the throw and its handler), the engine's own tables and
the `Graphics` half.

**Why `magnus::embed::init` was not used.** It does its own
`ruby_process_options` with `-e ""` and cannot carry the engine's JIT flags, and
its `Cleanup` guard would tie `ruby_cleanup` to a Rust value's scope instead of
the engine's own teardown point. `vm.rs` therefore calls `rb-sys` directly, in
the C++ order, and owns cleanup through a `Vm` guard (an explicit `finish`, a
drop on every error path). Every Ruby call it makes goes through `magnus` or
`magnus::rb_sys::protect`, so a raise is a Rust error, never a `longjmp` through
Rust.

**The order, kept exactly**: `ruby_sysinit` (the C++ also did it so that closed
stdio streams do not crash on some platforms), the stack marker
(`RUBY_INIT_STACK`), `ruby_init`, then `ruby_options` with `{"mkxp-z", "-e "}`
and the JIT options, `ruby_executable_node`, `ruby_exec_node`, the two UTF-8
default encodings, `ARGV` (the launch arguments appended and `uniq!` run), `$:`
(cleared, then the configured load paths as binary strings; the working
directory only for a build without `WORKDIR_CURRENT`, which this engine's builds
define). Then `runVm` defines the exception classes, the value classes, `Font`,
`Bitmap` and every other class (the `mriBindingInit` order), runs the configured
script runner, calls `ruby_cleanup(0)` and only then the engine's
`RGSSThreadData::rqTermAck` callback. A `ruby_options` rejected set of options
shows the C++ bootstrap's message box ("Invalid JIT settings?"), cleans up with
the state Ruby reported, and returns a failure; the acknowledgement still
follows.

**JIT, and what changed.** `--mjit` (Ruby 3.1's name; `--jit` for an older
build, chosen from `rb_sys::RUBY_API_VERSION_CODE`) with `--mjit-verbose=`,
`--mjit-max-cache=` and `--mjit-min-calls=`, or `--yjit`, in the C++ order, and
still the engine's `Config` decision. The command line has durable unit tests
(plain, MJIT with numbers, YJIT, and MJIT winning when both are on).

**The stack marker.** The C++ took the address of a local in
`mriBindingExecute`; `vm.rs` is called from that function and takes it in its
own frame, one Rust frame deeper. Ruby 3.1 takes the marker again inside
`ruby_options` and `ruby_exec_node` (Ruby's own locals), so the bound the game
actually runs with is Ruby's — the same one the C++ ended with; the Rust call
is only the one made before the VM exists. It is a plain upper bound for the
thread, which is the same thread that runs and cleans the VM up.

**ABI.** Appended to `MkxpzHostRuby`: `runVm(user, MkxpzRubyVmConfig,
acknowledge)` and the config struct (`Config::jit`, `Config::yjit`, the launch
arguments, the load paths, the optional `WORKDIR_CURRENT` fallback, the
`MkxpzRunnerScripts` pointer and `RGSSThreadData::rqTerm`). **Deleted with
their last callers** (the append-only exception of this file): `define`,
`defineValues`, `defineFont`, `defineBitmap`, `defineExceptions` and
`runScripts`; the `SusanooHost` wrappers `defineRubyClasses`,
`defineValueClasses`, `defineFontClass`, `defineBitmapClass`,
`defineExceptionClasses` and `runScripts`; `mriBindingInit`; and
`binding/binding-util.h` (its Ruby-version macros had no reader left).

**What still keeps the file alive, and in what order it goes.** Three things,
all because their last callers are C++ today: (1) `MkxpzEngineRubyModule`
(`System`, `CFG`, the `Kernel` methods, the `module RPG` source) and
`MkxpzEngineRubyHost` (the VFS/HTTP/JSON tables and `open_read`) — they become a
Rust engine-side table once `display/graphics.cpp`, `sharedstate.cpp` and
`eventthread.cpp` are Rust, because those are the files that hand them over;
(2) `MkxpzEngineRubyGraphics` — the render lock becomes a `Mutex` and the GVL
handover a Rust wrapper when `Graphics` itself is Rust, which is what makes
`rb_thread_call_without_gvl` disappear from C++; (3) `ScriptBinding` — its
`execute` can become a Rust `fn` once `main.cpp` is Rust, and `Terminate`/`Reset`
must then become a Rust `Result` (the plan's step 6) instead of a C++ `throw`, so
the `longjmp` no longer exists at all. When those three are Rust the file is
deleted; nothing in this wave was moved into another `.cpp` to look finished.

**The referee for it**: `tests/runner/check.sh` unchanged at **16 cases**, its
`Reset`, `custom`, `preload` and `names*` cases included; `tests/rbsurface/
check.sh` unchanged at **1 036 lines** (the VM's encodings show in it); the
crate's `tests/vm_lifecycle.rs` starts a real VM with launch arguments and load
paths, reads `ARGV`, `$:` and both default encodings back, and proves the
teardown by writing from an `at_exit` block that only `ruby_cleanup` can run;
the unit tests pin the command line. The XP test game on the desktop is
`SANITY: DONE 37 ok, 0 failed`, engine exit 0.

## The event loop — done 2026-11-22

Step 4's first half, and the biggest single file of the RGSS thread: the loop
`mkxpz_main` runs the engine with. It is
`crates/susanoo-app/src/event_loop.rs` plus `susanoo-host-event.h`.

**What moved.** The dispatch loop itself — the host's window events (size,
enter/leave, focus, close, keys with the modifier rules, text, the pointer and
its cursor, the app's background/foreground transitions, a quit), the engine's
own queue of requests and the `wake` a request makes, and the loop's state
(fullscreen, the cursor and its idle timer, the frame counter, the title a
counter cannot set yet, the text a game's field collected). So did
`handleMessage`'s switch, the request constructors (`requestFullscreenMode`,
`requestWindowResize`, `requestWindowReposition`, `requestWindowCenter`,
`requestWindowRename`, `requestShowCursor`, `requestTextInputMode`,
`requestSettingsMenu`, `requestTerminate`), `notifyFrame`,
`notifyGameScreenChange` and `cleanup`. Every window operation they ask for was
already the host's (`MkxpzHostLoop`), so a request is now one table call that
queues and wakes — the C++ in between was only the queue.

**The ABI.** `MkxpzHostEvent` (`susanoo-host-event.h`), installed by
`engine::install_tables` and **required**: `create`/`destroy` for the loop's
state, `process`, `cleanup`, `request` (one of `MkxpzEventRequest`), the
`fullscreen`/`showCursor` the engine reads back, `notifyFrame`,
`notifyGameScreen` and `takeText`. The engine side is declared in the same
header as `MkxpzEngineEventData`: one `RGSSThreadData` and seven functions —
`config` (the values the loop needs once, the title included), `setTitle`,
`postSizes` (the two `UnidirMessage`s `Graphics::checkResize` polls),
`windowAdjustDone`, `setResetFlags`, `sync` (the `SyncPoint`'s halt/resume).
None of them throws: a C++ exception must never unwind through a Rust frame.
The one call here that can, `Graphics::repaintWait`, stays in C++ inside
`EventThread::showMessageBox`, which is the only body of the old file that still
needs the engine's objects.

**What stays at this step.** `SyncPoint`, `RGSSThreadData`, the seven accessors,
and `EventThread` as a handle — its `state` plus one table call per method: 120
lines of new C++ in the file against 601 deleted. The `SyncPoint`, the flags
and the two messages were the next step ("The sync state", below).

**Deleted with their last callers.** `MkxpzHostHooks::event` — the hook the
C++ loop called for every event before dispatching it; the host's loop calls
the same function (`engine::filter_event`) directly now, and the pad and the
overlays still see every event first. `MkxpzHostLoop::pollEvent` and `wake` —
the loop reads and wakes the host's queue itself. In the file:
`EventThread::keyStates`, `EventThread::touchState` (**dead before this wave**:
no reader in C++ or Rust — the keyboard is the host's `keys` hook and touches
reach the pad through the host's own event filter — so the host keeps the
engine's own four-finger copy without a C++ mirror), `messageBodies` (never used),
`textInputLock`, `lockText` and `textInputBuffer` (the buffer is the loop's;
`Input.getText` calls `EventThread::takeText`), `pendingLock`/`pending`,
`fps.sendUpdates`, `cursorTimerId`, `pointerX`/`pointerY`, `MAX_FINGERS`, the
`REQUEST_*`/`UPDATE_*` enum, `handleAppEvent`, `handleMessage`,
`resetInputStates`, `updateCursorState`, `cursorTimer`, `post` and `setFullscreen`.

**The rules, ported as they were.** The cursor is the same function of the
pointer, the game's rectangle and the window's focus — including the C++'s
inconsistency that a mouse motion did not look at the focus, while every other
call site did. The fullscreen toggle is Return with Shift or Alt
(`anyAltToggleFS`), F1 asks for a settings menu that does not exist, F2 turns
the frame counter on and off with the pending title a fullscreen window cannot
show, F12 sets `rqReset` and its release sets `rqResetFinish` (both only with
`enableReset`). A message box's text is still wrapped at 70 columns on spaces
and tabs, still cut at 31 bytes by `MkxpzEvent::text` before it gets there, and
its repaint still ends only when the app stops. The text field still stops at
512 bytes, and the loop still resumes the threads on the way out ("just in
case").

**One bug fixed, on purpose.** `REQUEST_SETFULLSCREEN` used to call
`requestFullscreenMode` again from inside the loop. That method returns early
only when the requested mode equals the loop's member, and nothing on that path
changed the member — so `Graphics.fullscreen = true` (or `false`) made the loop
post the same request forever and never apply it. The case now applies the mode:
the host's `setFullscreen` and the loop's state, which is what the request meant
and what upstream's loop did. Nothing else about the toggle changed.

**The referees**: `tests/runner/check.sh` unchanged at **16 cases** (the
`reset`, `dispose` and both `names*_error` cases included — the last two hang in
the message box, by design), `tests/rbsurface/check.sh` unchanged at **1 036
lines**, and the synthetic XP game on the desktop (`tests/game/make.sh`, the
`run_engine` example, a private Xvfb) reaching its `SANITY: DONE`, which runs
the loop over a whole game: input, graphics, the render scenes, audio, movie and
the shutdown handshake.

## The sync state — done 2026-11-22

The rest of `eventthread.cpp`, and the last state the engine's threads still
synchronised through each other in C++: `SyncPoint` (the three gates that stop
the RGSS and audio threads while the app is in the background), the five
`AtomicFlag`s `RGSSThreadData` carried (`rqTerm`, `rqTermAck`, `rqReset`,
`rqResetFinish`, `rqWindowAdjust`) and the two `UnidirMessage<Vec2i>`s
`Graphics::checkResize` polls. It is `crates/susanoo-app/src/sync_host.rs` plus
`susanoo-host-sync.h`.

**What moved.** The gates and their handshake (`haltThreads`, `resumeThreads`,
`mainSyncLocked`, `waitMainSync`, `passSecondarySync` and `Util::lock`/
`unlock`/`waitForUnlock`): a flag, a mutex and a condition variable each, in
Rust. The five flags: five `AtomicBool`s, set, cleared, read and spun on
through the table (`AtomicFlag::wait`'s yield loop is `wait_flag`). The two
messages: one mutex-guarded slot each with the C++'s "changed" bit, so two posts
before a poll still collapse into the second.

**The ABI.** `MkxpzHostSync` (`susanoo-host-sync.h`), installed by
`engine::install_tables` and **required**: `create`/`destroy` for one run's
state, `setFlag`/`flag`/`waitFlag` over `MkxpzSyncFlag`, the five gate calls,
and `postSize`/`pollSize` over `MkxpzSyncSize`. The engine creates the state with
`RGSSThreadData` and frees it with it, so a handle is the whole of what C++
keeps (`void *sync`). `eventthread.h`'s `SyncPoint`, `EngineFlag` and
`EngineSizeMessage` are that handle and one table call per operation, with the
shapes `SyncPoint`, `AtomicFlag` and `UnidirMessage` had — that is why
`graphics.cpp`, `main.cpp`, `sharedstate.cpp` and `binding/ruby-bootstrap.cpp`
kept their call sites (`rqTerm.set()`, `if (rtData.rqTerm)`,
`windowSizeMsg.poll(units)`) unchanged. `EngineFlag` is what `Graphics::
repaintWait` now takes as well: its body became a template with the two
instantiations (`AtomicFlag` for the message box's own flag, `EngineFlag` for
`rqResetFinish`), so the repaint loop is still one function.

**The order, ported as it was.** A halt locks the reply gate *before* the main
gate, waits for the RGSS thread to unlock the reply (that unlock is the ack;
`Graphics::checkSyncLock` asks `mainSyncLocked` first and reports at the frame
boundary) and only then locks the secondary gate — so the threads behind the
RGSS thread stop once it sleeps, and no order of the three can deadlock. A
resume unlocks the main gate (one waiter) and then the secondary one (all
waiters). A halt that finds the threads halted does nothing; a resume that finds
them running does nothing. Eleven unit tests in `sync_host.rs` pin the order with
`recv_timeout` deadlines (5 s for a wake-up that must come, 50 ms for a thread
that must still be blocked), including the fourth case: a thread in
`passSecondarySync` sleeps through a halt and wakes on the resume.

**What stays, and why.** `EventThread` (its `state` and one request per method),
`RGSSThreadData`'s plain fields (`Config`, `argv0`, the resolution ratio and the
screen offset `sharedstate.cpp` reads), the two accessors the host's loop calls
(`config`, `setTitle`) and `showMessageBox`'s repaint wait. `MkxpzEngineEventData`
lost four entries with their functions (`postSizes`, `windowAdjustDone`,
`setResetFlags`, `sync`): the loop is Rust and this state is Rust's, so it
reaches the state through the handle instead of calling back into C++ for it. The
one thing that had to stay a call by its nature — the drawable's size, which
`postSizes` read through the host — is `window::drawable()`, the same function
the host's `drawableSize` entry calls.

**Dead paths removed (verified).** `AtomicFlag`'s `reset()` (no caller),
`SyncPoint`'s `haltThreads`/`resumeThreads`/`passSecondarySync` as C++ methods
(the loop calls the host table now), `RGSSThreadData::alcDev` (set in the
constructor, **never read** anywhere in `src` or `binding`), so with it went
`typedef struct MKXPZ_ALCDEVICE ALCdevice;` and the `-DMKXPZ_ALCDEVICE` define
in `src/meson.build` and `runtime/build-android.sh`.

**The referees**: `tests/runner/check.sh` unchanged at **16 cases**,
`tests/rbsurface/check.sh` unchanged at **1 036 lines**, the desktop XP game
(`tests/game/make.sh`, the `run_engine` example, a private Xvfb) reaching
`SANITY: DONE 37 ok, 0 failed` and the engine exiting with status 0. The
background path (halt and resume) has no desktop trigger — it is the app's
lifecycle on Android — so the unit tests are its referee here.

## The frame cycle — done 2026-11-22

The rest of `display/graphics.cpp`: what a frame draws, in what order, and how
it is shown. It is `crates/susanoo-app/src/frame_host.rs` plus
`susanoo-host-frame.h`, its own `MkxpzHostFrame` table.

**What moved.** The screen's composite (`ScreenScene::composite`): the frame is
opened, the animated bitmaps step at the engine's runtime, every live tilemap
prepares in the order it was made, the scene plan is drawn (a viewport
recursively inside its clip, its effects over the children, a hiding flash
replacing them; every other entry described from its record), and the
brightness dim is a flat quad over the finished picture. The scene's nested plan
and the geometry-change loop (`notifyGeometryChange`/`notifySceneGeometry`),
including the viewport sync before a viewport draws. The present
(`GraphicsPrivate::swapGLBuffer`): the frame clock's speed and delay, the host's
overlay, the window's swap and the frame count. And the frame bodies of
`Graphics::freeze`, one `Graphics.transition` step and a fade's frozen step.
`Graphics::update`, `repaintWait` and `snap_to_bitmap` keep their checks, their
lock and their `notifyFrame`/average sample; only the drawing and the present
are the host's.

**The ABI.** `MkxpzHostFrame` is installed by `engine::install_tables` and
**required**: `composite(screen, runtime)`, `redraw(screen, runtime, vsync,
speed)`, `freeze(screen, slot, runtime)`, `transitionStep`, `fadeStep`,
`present(vsync, speed)` and `presentOnly`. Each answers 0 when it drew or 1 with
the `MKXPError` message the facade raises in its own C++ frames — a tilemap that
cannot make a bitmap static is the only real failure, and a panic is caught and
reported the same way. The C++ `SusanooHost::frame()` aborts when the table is
missing, like `scene()` and `graphics()`.

**One implementation.** The frames are not a second renderer: the plan, the
clip, the effects and the dim are `scene_host`'s and `graphics_host`'s own
calls, the quads are `render`'s table entries without the C++ forwarding, and
the present is `render::present` (the window table's own `swap`). The overlay is
the hook `engine::run` installed (`engine::draw_overlay`), not a second overlay.

**The order, kept.** `Graphics.update` still waits for the window adjust, sets
the clock, asks the frame rate for `Input#recalc_repeat`, runs
`checkShutDownReset`, the sync lock, the frozen/skipped verdict, `checkResize`,
then draws and presents, then `notifyFrame` and the average sample. A transition
still checks `rqTerm`/`rqReset` between steps (destroying the map before the
longjmp), syncs, draws, resizes and presents in that order. The render lock is
still the `Graphics` binding's, and the GVL is still dropped by
`rb_thread_call_without_gvl`; a `Reset`/`Terminate` `throw` still unwinds only
through C++ frames.

**What C++ keeps, and why.** `Graphics`' Ruby-facing methods and their `gra`
calls, the shutdown/reset flags and `SyncPoint`, the window messages and
`checkResize`, the render lock, the transition map's `BitmapOwner` and the
movie shim (the sprites, the frame bitmap and the `Graphics.update` loop the
player calls), and `Graphics::reset`'s disposable loop. Each either throws or
touches the VM.

**Dead paths removed (verified).** The C++ `HostRender` namespace and
`display/host-render.h` (the forwarding itself), the C++ copy of the geometry
notification (`readSceneGeometry`/`notifySceneGeometry`/`drawSceneRecord`/
`drawViewportRecord`/`drawHosted`/`drawItems`/`prepareTilemaps`),
`Bitmap::updateAnimations`' C++ entry, and `SusanooHost::overlay` (the Rust
frame calls the hook directly).

**The referees**: `tests/runner/check.sh` unchanged at **16 cases**,
`tests/rbsurface/check.sh` unchanged at **1 036 lines**, and the desktop XP game
(`tests/game/make.sh`, the `run_engine` example, a private Xvfb,
`SUSANOO_RENDER=present`) reaching `SANITY: DONE 37 ok, 0 failed` with all
thirteen render scenes drawn and the engine exiting with status 0. Two runs in
the same renderer produce identical goldens; `tests/golden/xp`'
`tilemap`, `tilemap_mega`, `viewport` and `window` are pixel-identical to them,
and the rest differ only by the device-vs-desktop presentation (the runner's
pixel dumps, taken before this move in the same renderer, are byte-identical).

**What is next.** `display/graphics.cpp` is now the `Graphics` facade plus the
movie shim; the next step is `Graphics` itself (its `MKXPZ_RUBY_GRA_*` calls and
the disposable loop) and then the movie shim, which needs the Ruby-side
`Graphics.play_movie` call to become the same kind of order. After that the
`MkxpzHostRender`, `MkxpzHostRenderFrame` and `MkxpzHostWindow` tables have no
C++ caller left and belong to the ABI step (7), not to this file.

## The referee stays the same

`tests/rbsurface/check.sh` (1 036 lines, the whole Ruby surface byte-identical)
and the device run (XP 35/35, VX 3/3, 16 goldens at 0 differing pixels,
Infinite Fusion) decide every wave. A wave that changes the picture is wrong
even if it compiles.

## Two things measured while planning

- `display/*.cpp` contains **no** `VALUE`/`rb_` reference at all: the elements do
  not touch Ruby, they hold state and push geometry to the host. That is why
  wave 2 can move them into `crates/susanoo-scene` without rewriting a binding.
- `mkxp_shader_*` (the 34 GLSL files under `runtime/mkxp-z/shader/`, 1 028
  lines, embedded as `.xxd` arrays) are referenced by **nothing**: the renderer
  is Rust and WGSL. They are dead assets, not C++ — deleting them also drops
  `-DMKXPZ_HAVE_EXTRA_SHADERS` and the `extra_shaders` option, which would
  change `CFG.to_hash`'s key list in the referee's baseline. Worth doing once,
  as its own commit with the baseline regenerated on purpose.
- **`magnus` 0.9 and Ruby-owned Rust objects: answered.** Mutability goes
  through interior mutability, not `&mut self`: magnus's own
  `examples/mut_point.rs` wraps `struct MutPoint(RefCell<Point>)` with
  `#[wrap(class = "Point")]` and every method takes `&self`, borrowing
  `self.0.borrow()` to read and `self.0.borrow_mut()` inside to write. The
  shapes that fail are the ones I tried first (`fn m(&mut self, ..)` with
  `method!`, `function!` with an `Obj<T>` parameter, `Obj::set`, which does not
  exist). So wave 6 is: `#[wrap(class = "Color")] struct Color(RefCell<ColorData>)`,
  `_dump`/`_load` as `method!`/`function!` on that, and the class defined from
  `susanoo_ruby::define`. Worth a small test in `crates/susanoo-ruby/tests/`
  before the wave starts, so the pattern is pinned by the compiler and not by
  this note.

## Decisions taken while porting

- **Fewer files wins.** When a class can live inside an existing C++ file until
  its wave, do that instead of keeping a separate `.cpp`; `sprite.cpp`/`.h`
  disappeared entirely that way (the class moved next to its switchboard) while
  its `draw` stayed climbing C++ — a file with no reason to exist is worse than
  a class in a file that does.
- **The append-only rule protects a boundary that this repo does not have.**
  `susanoo-host*.h` is the seam between two artefact sets only while they are
  built separately; engine and app are built from one tree and shipped as one
  library. So an entry may be deleted together with its last caller. What must
  never change is the *meaning* or the *order* of an entry somebody still uses.
- **State and typed data move first; bodies that need another wave's file stay
  thin C++ until that wave lands.** That is what keeps every commit buildable.
- **Rust traits are the seam inside Rust.** `susanoo-ruby` may not depend on
  `susanoo-app`, so object operations are declared as a trait in the former and
  implemented in the latter, registered once at startup — instead of another
  C host table.

## The Graphics facade, gone (2026-11-22)

`display/graphics.cpp` (1 044 lines), `display/graphics.h` and `display/scene.h`
were the engine's last `.cpp` of the display classes; all three are deleted and
the engine's `Graphics` is `crates/susanoo-app/src/graphics_engine.rs`.

- **The state machine** is Rust's, in the C++ order: `update` (window-adjust
  wait, clock sample, `Input#recalc_repeat`, shutdown and reset checks, the sync
  point, the frame decision, the resize poll, the present and the frame
  counter), `wait`, `freeze`, `transition`, both fades, `reset` (every live
  bitmap, then the live disposables under the render lock, then the repaint
  wait), `snap_to_bitmap`, `screenshot`, the resizes, `center`, the scale pair,
  the properties and the movie shim (around `movie_player.rs`).
- **The screen's record** is the graphics engine's: `SharedState` keeps the
  `void *` record the engine's `start` answers, there is no C++ `Scene` class,
  and the geometry the old `ScreenScene::updateReso` moved is a record call.
- **The three Ruby scene calls** (`MkxpzEngineRubyScene`: the screen's record, a
  viewport's, a disposal under the graphics lock) are `scene_host.rs`'s
  `HOST_SCENES`, installed from `engine.rs`; the C++ table and the symbol are
  gone.
- **What the engine keeps** is `MkxpzHostGraphicsEngine`
  (`susanoo-host-graphics.h`): `start`/`finish`, `run`, `waits`/`locked`,
  `lock`/`unlock`, `repaint`, `screenMapping`. GVL handover and the recursive
  render lock cannot be Rust's, and `terminate`/`reset` are Ruby `longjmp`s, so
  `binding/ruby-bootstrap.cpp` (825 → 596 lines) keeps exactly those: one GVL
  call, one lock pair per the operation's rule, and the two longjmps an
  operation's `MKXPZ_GRAPHICS_TERMINATE`/`_RESET` answer asks for.
- **No C++ caller is left** for `MkxpzHostScene`, `MkxpzHostFrame`,
  `MkxpzHostFilm`, `MkxpzHostBitmap` or `SusanooHost::{layout,speed,
  displaySize}`: Rust calls its own functions. Deleting those tables (the rule
  above allows it once the last caller has moved) is the next ABI step.
- **The bitmap facade went with it**: `display/bitmap.h` (and `surface.h`,
  `pixels.h`, `rotate-rect.h`, its only dependencies) had no includer left once
  `Graphics` made its own bitmaps through the host, so `display/` holds
  `font.h` alone. `susanoo-host-ruby-scene.h` went the same way: the scene
  classes' three engine calls are `scene_host.rs`'s `HOST_SCENES`.

## The shared state, gone (2026-11-22)

`sharedstate.cpp` (569 lines) and `sharedstate.h` were the last object the engine
built for itself: `SharedState` held the `FileSystem`, the `SharedFontState`, the
default `Font`, the clock, the screen's record and the `RGSSThreadData` it was
made from, and `Config::read` mapped the host's resolved values into a struct of
about seventy fields. All of it is the host's now.

**What moved.** `shared_host.rs` (`MkxpzHostShared`) owns the run and its whole
lifetime:

- `start` is `SharedStatePrivate`'s construction followed by its `init`, in the
  engine's order: a fresh search path (`reset`, symbolic links allowed or not),
  the audio mixer's shape (the BGM track count and the SE voice count, once,
  before any call), the font registry from the configuration's knobs, the
  `Input` object at the fixed frame rate, `Graphics` — then the clock starts and
  the search path is mounted (the patches, the version's archive when it is
  there, the game folder, the RTPs), the path cache is built, the "Fonts/" files
  are handed to the registry, and finally the version's scene rules, the class
  defaults and the engine's default `Font`;
- `finish` is `finiInstance`: `Graphics` ends and the search path is dropped;
- `mount`/`unmount`/`reloadPathCache` are `FileSystem::addPath`,
  `removePath` and `reloadPathCache` (the VFS is `vfs_host.rs`, the listing and
  the path cache `files.rs`, so these are the host calling itself);
- `runTime` is the clock, and `frame` is still the per-frame TERMINATE/RESET
  decision. A start that fails because the player was already quitting is not a
  failure, exactly as `SharedState`'s constructor let a game terminate while the
  path cache was being built.

`config_host.rs` owns the configuration: one resolution per process, kept, with
the text the engine reads and the merged JSON behind it. `MkxpzHostConfig` is
`load`, `number`/`setNumber`, `text`/`setText`, `count`/`item`,
`messageCount`/`message` and `raw` over `MkxpzConfigField`, and `config.h` is a
stateless `Config` whose members are calls into it — the same member names, so
the call sites read as they did. `MkxpzConfigValues` and the 200-line mapping
are gone with it.

`font_host.rs` makes the registry from its own configuration (`create_registry`,
`add_file`, `init_defaults`) and creates the engine's default `Font` itself
(`create_default_object`), so `SharedFontState` and the C++ `Font` class are
gone; `display/font.h` is one call.

**What stays, and why.** The engine's thread state (`RGSSThreadData`, its flags
and its `EventThread`), the current run (`currentRun()`, which is what
`SharedState::instance` was), and the two checks: `engineCheckShutdown` and
`engineCheckReset` ask the host for the decision, acknowledge and then call
`scriptBinding->terminate`/`reset` — Ruby `longjmp`s, which must never pass
through a Rust frame, so they stay in `eventthread.cpp` with no Rust frame below
them. `mkxpz_engine_shared_input` (`MkxpzEngineSharedInput`) moved to
`susanoo-host.cpp` and lost two entries: the clock is `shared_host::run_time`
and the mouse mapping is `graphics_engine`'s, so `Input` reads them from the host
directly.

**What the engine reads of the configuration now.** Sixteen integer fields
(`rgssVersion`, `fullscreen`, the two FPS flags, `anyAltToggleFS`,
`enableReset`, `enableSettings`, `syncToRefreshrate`, the five JIT/YJIT ones,
`useScriptNames` and the two editor flags), seven texts (`gameTitle`,
`gameScripts`, the window's title, the game folder, `userConfPath`,
`customDataPath`, `customScript`) and four lists (the launch arguments, the load
paths, the preload and postload scripts). Everything else — the screen's sizes,
the search path's lists, the fonts' knobs, the mixer's sizes, the scaling
factors — is the host's alone.

**The referees.** `tests/rbsurface/check.sh` unchanged at **1 036 lines**;
`tests/runner/check.sh` unchanged at **16 cases**; the desktop XP game
(`tests/game/make.sh`, the `run_engine` example, a private Xvfb and the host's
Vulkan loader) reaching `SANITY: DONE 37 ok, 0 failed` and status 0; Rust
`nextest` at **1 262 tests**, `clippy -D warnings`, `fmt` and `cargo deny`
green. Two `config_host` unit tests cover the field table and the two fields the
engine writes; four in `shared_host` cover the archive's name, the mount order,
the per-frame decision and the clock.

## The start-up and the event thread, gone (2026-11-22)

The entry point and the last state the engine's threads owned: `main.cpp`
(`mkxpz_main`, 314 lines) and `eventthread.cpp` (279), with `eventthread.h`
(257) and the start-up table's header (`susanoo-host-startup.h`, 172). The
engine now has **two** `.cpp` files and no `main`: the host calls the start-up
and the stop itself.

**What moved.** `mkxpz_main`'s body is `crates/susanoo-app/src/startup_host.rs`'s
`run(arguments)`: the argv working-directory rule (Android's
`--mkxpz-game-folder=`), `Config::read` and its messages, the
`MKXPZ_STARTUP_*` step list (window title, fullscreen, screen saver, no-sync,
the event thread, the run's data, the two sizes, the key bindings, the RGSS
thread, the loop, the terminate / wait / join / stuck / report / cleanup /
shutdown handshake), the two threads and the ack wait. The run's
synchronisation state is `sync_host.rs`'s, its loop `event_loop.rs`'s (the loop
now fills its own engine data — the configuration and the title — from
`config_host.rs`, through `engine_config`/`engine_set_title`), the run itself
`shared_host.rs`'s, the configuration `config_host.rs`'s and the VM
`ruby_host.rs`'s (`runVm` is started by the start-up instead of the C++
`ScriptBinding::execute`). Nothing of the plan crosses the ABI any more.

**What the engine keeps, thin.** `MkxpzEngineRun` (`susanoo-host.h`) is the two
handles of the run in progress and `mkxpz_set_engine_run` sets it; the engine's
C++ reads it for the message box, the text field and the two script calls.
`engineCheckShutdown`/`engineCheckReset` and the message box's repaint wait
(`EventThread::showMessageBox`) are `binding/ruby-bootstrap.cpp`'s now: they
end in `scriptBinding->terminate`/`reset`, which are Ruby `longjmp`s, so they
stay C++ and no Rust frame sits between the throw and its handler.
`MkxpzEngineSharedInput` (the `Input` object's three calls) kept its shape and
reads the run's handles.

**Deleted with their last callers** (the append-only exception of this file):
the whole `MkxpzHostStartup` table (`susanoo-host-startup.h`,
`mkxpz_set_host_startup`, `SusanooHost::startup`, `MkxpzStartupFacts`,
`MkxpzStartupPlan`, `MkxpzStartupTexts` and its `Answer`/`release` handles),
`mkxpz_main`, `MkxpzHostRuby::runVm` and `SusanooHost::runVm` (the start-up
calls `ruby_host::run_vm_now`), `MkxpzRubyVmConfig` (the start-up builds
`ruby_host::VmConfig`), `ScriptBinding::execute` and `mriBindingExecute` with
its script-list builder (the postload list `rgss_main` asks for kept its
builder), `RGSSThreadData`, `EventThread`, `EngineFlag`,
`EngineSizeMessage`, `currentRun`/`setCurrentRun`, and with them
`eventthread.{h,cpp}`, `main.cpp` and `susanoo-host-startup.h`. The host's
start-up still reads `Config` through `MkxpzHostConfig`; the engine's `Config`
facade is unchanged and stateless.

**The referees.** `tests/runner/check.sh` unchanged at **16 cases** (the
`reset`, `dispose`, the two `names*_error` message-box hangs included),
`tests/rbsurface/check.sh` unchanged at **1 036 lines**, the synthetic XP game
on the desktop (`tests/game/make.sh`, the `run_engine` example, a private Xvfb
and a hard timeout) reaching `SANITY: DONE 37 ok, 0 failed` with the engine
exiting 0, Rust `nextest` at **1 265 tests**, clippy `-D warnings`, `fmt` and
`cargo deny` green, and the desktop engine built from scratch
(`./runtime/build.sh configure && build`).

## The engine's own Ruby tables, gone (2026-11-22)

`binding/ruby-bootstrap.cpp` (669 lines) — the engine's last `.cpp` besides
`susanoo-host.cpp`, and with it the whole `binding/` directory — is deleted.
What it still held were three tables the app read out of the engine's shared
library by name, and they are the app's own Rust now:

- **`MkxpzEngineRubyModule`** (41 entries): the calls the Rust `System`, `CFG`
  and `Kernel` surface makes into the engine. It is `crates/susanoo-app/src/
  ruby_host.rs`, over the host's own state — the clock (`shared_host`), the
  configuration (`config_host`: the RGSS version, the three titles, the editor
  flags, the merged JSON and one member of it, the custom data path), the VFS
  (`vfs_host`: `file_exist?`, the game-file open and the error texts), the
  search path's mounts (`shared_host`), the font registry's default family
  (`font_host`), the window loop (`event_loop`: a rename, the settings menu, the
  message box), the platform (`system_host`), `module RPG` and `Debug()`.
- **`MkxpzEngineRubyHost`** (4 entries): the host's file, HTTP and JSON tables
  and the game-file open — one pointer each to tables this crate already owns.
- **`MkxpzEngineRubyGraphics`** (1 entry): the render lock, the GVL handover and
  the failure mapping. It is `graphics_engine.rs`'s `RUBY_GRAPHICS`.

**The dangerous part, split.** The C++ kept `rb_thread_call_without_gvl`
because the GVL is the VM's, and the two `longjmp`s a terminated or reset run is
(`scriptBinding->terminate`/`reset`, a C++ `throw`). Both are gone as *control
flow*: the no-GVL body is `graphics_engine::execute` alone, a Rust closure that
touches no Ruby object and is panic-caught, run through
`susanoo_ruby::host::without_gvl`; the recursive render lock is taken **inside**
that region and released before the answer is looked at, exactly where
`graphicsWaitingCall` took it, so a run that must stop does not hold it. The
operation answers `Ok` or one of `End::{Failure,Terminate,Reset}`, which becomes
a `MkxpzRubyFailure` (the engine's `Exception::Type` and the message, with
`SystemExit`/`Reset` carrying the C++'s own single space) and
`crates/susanoo-ruby` raises it at its own boundary. So nothing raises across
the ABI, and **no Ruby `longjmp` crosses a Rust frame — there is none**: a
termination is a value now, and the message box's own stop, which the C++ caught
and swallowed, is swallowed here (`ruby_host::show_message_box`).

**The other two tables that went with it.** `MkxpzEngineSharedInput` — the
`Input` object's three calls into the engine's C++ (`checkShutdown` with a
`longjmp` and two event-loop calls) — was read by this crate and nothing else,
so it is `rgss_input.rs`'s own calls (`ruby_host::check_shutdown`,
`event_loop::{send_request, take_text_now}`) and the C++ block is deleted with
`mkxpz_engine_shared_input`. `MkxpzEngineRuby` (the RGSS version) is
`ruby_host.rs`'s too, and `mkxpz_engine_ruby` is gone from `susanoo-host.cpp`.

**The data moved with them.** The three `module_rpg*.rb.xxd` C arrays are
`crates/susanoo-app/assets/rpg/module_rpg{1,2,3}.rb` — the Ruby sources
themselves, `include_bytes!`d, and the C++ `module_rpg*_len` counts are their
lengths (the trailing NUL of the old arrays was never part of the length). The
`System::VERSION` string (`MKXPZ_VERSION "/" MKXPZ_GIT_HASH`) is baked in by
`crates/susanoo-app/build.rs` with the same `git rev-parse --short=7 HEAD`
meson's `vcs_tag` runs, and meson's `unknown` fallback.

**Deleted from C++**: `binding/ruby-bootstrap.cpp`, `binding/meson.build`, the
three `.xxd` files, `src/binding.h` (the `ScriptBinding` vtable),
`susanoo-host-ruby-module.h`, `susanoo-host-ruby-host.h` and
`susanoo-host-ruby-graphics.h`; `engineRgssVersion`/`mkxpz_engine_ruby`, the
whole `MkxpzEngineSharedInput` block, `engineCheckShutdown`/`engineCheckReset`
and their declaration, and the `MkxpzEngineRuby` table of
`susanoo-host-ruby.h`. `subdir('binding')` left the meson build. The engine's
C++ (`src`, `.cpp` and `.h`) is **7 585 → 6 359** lines and its `.cpp` count
**2 → 1** (`susanoo-host.cpp` 892 → 803, `susanoo-host.h` 2 070 → 2 038,
`susanoo-host-ruby.h` 87 → 83, `susanoo-host-graphics.h` 149 → 143).

**One bug found on the way**: `CFG[name]` leaked the copy of the merged options
`rawSettings` made for it — the C++ never released the handle it took the member
out of. `config_host::raw_setting` releases it; nothing a script can see
changed.

**Referees.** `tests/runner/check.sh`: **16 cases unchanged**, the two
`names*_error` cases included — they hang in the message box, which is the
host's own now, and `run.sh` still requires the timeout. `tests/rbsurface/
check.sh`: **1 036 lines unchanged** — the whole Ruby surface, `System::VERSION`
included (its hash is normalised by the script), `System.puts`, `CFG`,
`System.mount`/`unmount`/`file_exist?`/`data_directory`, `module RPG`. Rust
`nextest`: **1 265 tests, 4 skipped**; `clippy -D warnings` and `fmt` clean; the
desktop engine and app build. The synthetic XP game on the desktop under a
private Xvfb (`SANITY: DONE **37 ok, 0 failed**`, engine exit 0), with its
`tilemap`, `tilemap_mega`, `viewport` and `window` goldens pixel-identical and
the other seven differing only by the device-vs-desktop presentation, as
recorded for the previous waves. On this host the run needs the system's Vulkan
loader on `LD_LIBRARY_PATH` (`/run/opengl-driver/lib`) and an ICD
(`VK_ICD_FILENAMES=…/intel_icd.x86_64.json`), otherwise the loader finds no
adapter inside the devshell and `Bitmap.new` answers `Failed to allocate
bitmap` — that is an environment fact, not a behaviour of this wave. The VX
test game was **not** run: it does not finish headless (`tests/game/README.md`).

**The ABI is gone.** `susanoo-host.cpp`, all `susanoo-host*.h` tables, the
Meson build and the `dlopen` in `crates/susanoo-app/src/engine.rs` were the
last step; see "The C ABI, gone" below.


## The C ABI, gone (2026-11-22)

The last step: `runtime/mkxp-z/src/susanoo-host.cpp` and every
`susanoo-host*.h` table are deleted, with the whole `runtime/mkxp-z` tree. The
host's state was already Rust, so the setters and getters had no reader left;
what the tables did is now an ordinary Rust call.

- **The start-up is Rust's and direct.** `crates/susanoo-app/src/engine.rs` no
  longer opens a library: its `install` hands `susanoo-ruby` the Audio, Input
  and Graphics modules, the Font registry, the value classes, the Bitmap store
  and the display records, then `run` enters the game folder and calls
  `startup_host::run`. The `EngineRun` handles, the speed knob, the overlay,
  the layout and the event filter are plain functions and statics in that
  module.
- **No C++ build, no packaging.** `runtime/build.sh`,
  `runtime/build-android.sh`, `runtime/android-deps` and the Meson tree are
  deleted. `android/build-apk.sh` packs `libsusanoo.so` and `libruby.so` (and
  what `libruby.so` needs); `android/dev/install.sh` no longer builds an
  engine. The devshell profile `.#engine` builds the CRuby fork only.
- **What stays.** mkxp-z's Ruby 3.1 fork (`runtime/ruby-host`,
  `runtime/ruby-android`) — the one external dependency in C, with `rb-sys`
  and `magnus` reading its headers and `RbConfig` — and the bundled fonts,
  moved to `runtime/fonts` with their existing licence
  (`LICENSE.mkxp-z-with-https.txt`).
- **The frozen references.** `crates/susanoo-app/tests/render_abi.rs` now
  hangs the packet layouts and opcode orders on literal lists instead of the
  deleted header, and `crates/susanoo-font/tests/reference/golden/bundled.txt`
  keeps the FreeType reference output for the bundled fonts after `ref.cpp`
  was deleted.
- **Referees.** `tests/rbsurface/check.sh` and `tests/runner/check.sh` run the
  `run_engine` example with a game folder only (no `.so`), and the frozen
  baselines stay unchanged. `readelf -d` / `nm -D` on the desktop binary and
  on the APK's `libsusanoo.so` show no `libmkxp-z` and no `mkxpz_*` symbol.

## Rules

- One wave at a time per subsystem; a wave deletes its own files and nothing
  else's.
- No behaviour may move into a second implementation: a Rust `Rect` is *the*
  `Rect`, not a mirror of a C++ one.
- The append-only rule of `susanoo-host.h` held for the seam while it
  existed; the seam is gone.
- **The exception to the append-only rule (decided by the owner).** The
  append-only rule protects the boundary between two separately built
  artefacts. Inside this repo there is no such boundary: the engine and the app
  are built from one tree and ship as one library. So an entry of a table
  (`susanoo-host*.h`, `MkxpzEngineRuby*`) whose last caller has moved may be
  deleted together with that caller. The rule that still holds: never change
  the meaning or the order of an entry a caller still uses. Each deletion is
  recorded in its commit message, so the exception is visible in history.
