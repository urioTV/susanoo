# Renderer

Susanoo draws with **`wgpu`** (`crates/susanoo-render`), on Vulkan first and on
OpenGL ES when the device cannot give Vulkan a device or a presentable native
surface.
There is no other renderer: the engine has no context of its own. The game's
picture is the only thing it paints, on one device and one surface (the
`ANativeWindow` of the host's `SurfaceView`). The launcher, the on-screen pad and
the pause menu are Compose in the Kotlin host, not part of this renderer. See
[Backends](#backends).

## Why quads

Everything RGSS draws is a textured, tinted rectangle: a sprite, a bitmap blit,
a window piece, a tile. So the renderer's primitive is one quad, and the engine
describes a frame as a list of them.

```rust
pub struct RenderQuad {
    pub dst: [f32; 4],      // where, in screen pixels (negative extents mirror)
    pub src: [f32; 4],      // what, in texels: x0, y0, x1, y1
    pub tint: [f32; 4],     // multiplied into the texel, alpha included
    pub rotation: f32,      // radians, clockwise on screen, around `origin`
    pub origin: [f32; 2],
    pub tone: [f32; 4],     // rgb added, w = grey
    pub color: [f32; 4],    // mixed in by its alpha
    pub bush: [f32; 4],     // slope, intercept, opacity, flags
    pub clip: [i32; 4],     // scissor; width < 0 means none
    pub texture: i32,
    pub blend: i32,
    pub effects: u32,       // what the engine applied and this quad does not carry
}
```

One vertex shader and one fragment shader (`src/quad.rs`, `src/blend.rs`) apply
the tint, the tone, the colour and the bush rules in the engine's order, so a
quad draws exactly as mkxp-z's GLSL did. The blend mode comes from the engine's
four RGSS modes, with the engine's own blend factors, so a quad lands on the
same pixels it did in mkxp-z.

## The pieces

- `gpu.rs` — instance, adapter, device. The run's backends in order
  (`gpu::Backend`): Vulkan, then OpenGL ES. Inside one backend a software
  device (lavapipe, SwiftShader) is taken when there is no hardware one.
- `quad.rs` — the quad, its vertex layout, the shaders.
- `blend.rs` — the blend modes and the same arithmetic on the CPU (the tests
  check the GPU against it pixel by pixel).
- `renderer.rs` — one pipeline per (target format, blend mode); a `Draw` is a
  view, a size, the textures, a batch of quads, a clear colour and a scissor.
- `target.rs` — offscreen textures, and reading one back as RGBA.
- `surface.rs` — the swapchain over a native Android surface
  (`android_window.rs` gives `wgpu` the `ANativeWindow` handle); it fits the
  picture to the surface with its aspect kept, and rebuilds on resize and on
  `Lost`/`Outdated`.
- `transition.rs`, `bitmap.rs` — `Graphics.transition`, and the bitmap
  operations (fill, blit, blend, gradient, hue, blur, radial blur).
- `tests/gpu.rs` — the pixel tests; they need a driver and run with
  `LD_LIBRARY_PATH=/run/opengl-driver/lib` (NixOS keeps the Vulkan loader
  there; `SUSANOO_GPU_BACKEND=gl` runs the same tests on the fallback).

## Backends

`wgpu` is asked for one API at a time, and the run keeps a list of them:

| Order | When |
|---|---|
| `vulkan`, `gles` | nothing set, or `auto` / `SUSANOO_GPU_BACKEND=auto` |
| the order written | `SUSANOO_GPU_BACKEND=vulkan,gl` (a comma-separated list) |
| one API only | `SUSANOO_GPU_BACKEND=vulkan` or `=gl` — a forced backend never falls back |

`SUSANOO_GPU_BACKEND` is the environment knob for developers running the host
tests; on Android the same setting is the system property `debug.susanoo.gpu_backend` (`adb shell setprop
debug.susanoo.gpu_backend gl`). An unknown name is logged and the default order
is used, so a typo cannot leave the app without a device.

A backend is **tried**, not assumed: `gpu::Gpu::for_android_window` walks the
order and for each backend

1. builds an instance for that API alone,
2. enumerates its adapters, dropping `Other` and ranking a discrete GPU before
   an integrated one, a virtual one and a CPU device (the first candidate that
   works wins, so a machine with lavapipe still uses its real GPU),
3. creates a surface for the native window and asks the adapter what it can present:
   empty format, present-mode or alpha-mode lists are a refusal — that is what
   `wgpu` reports for an adapter the compositor cannot present with,
4. requests the device, then **configures the swapchain**; a configuration
   that cannot be made is a failure of that backend, not a black window,
5. drops the probe's surface and hands the device to the caller.

So the fallback triggers on all three real causes: no Vulkan adapter, no
device, and an adapter that exists but cannot present on this window. The
device the probe opened is kept for the first frame (`render.rs`'s `PROBED`):
a start-up opens one device and throws nothing away, and the backend that won
is the one every later surface is made on — across an Android pause, too.

`gpu::Backend`, `gpu::parse_preference` and `gpu::first_working` are the whole
strategy and are tested without a GPU (`cargo test -p susanoo-render --lib`):
the order, the forcing, the reasons collected when nothing works, and the
fallback itself driven by fake attempts.

### Checking the fallback

- **A backend on its own:** `SUSANOO_GPU_BACKEND=gl` (host tests) or
  `adb shell setprop debug.susanoo.gpu_backend gl` runs everything on OpenGL ES;
  the pixel tests (`cargo nextest run -p susanoo-render`, `rs-test-gpu`) pass on
  both.
- **The real fallback, host:** `VK_DRIVER_FILES=/nonexistent` leaves the
  Vulkan loader without a driver, so `auto` has to fall back. The log says
  `gpu: vulkan cannot draw: no GPU adapter …; trying the fallback`, then
  `gpu: drawing on OpenGL ES after vulkan could not`.
- **The real fallback, emulator** (a procedure from an earlier run; not re-run
  for this document): `SUSANOO_EMULATOR_NO_VULKAN=1
  android/emulator.sh start` boots the guest with GLES only (the ICD has no
  physical device), and the app's `auto` order then presents with OpenGL ES.
  The guest's GLES implementation matters: the default
  `-gpu swiftshader_indirect` presents the UI but does not rasterize into the
  offscreen framebuffers the renderer draws a game into (frames come out
  black, while `clear`s, texture writes and readbacks work); with
  `SUSANOO_EMULATOR_GPU=angle_indirect` the same build draws and reads back
  correctly. An emulator run of a GL fallback is therefore only meaningful on
  ANGLE until the SwiftShader translator renders into user framebuffers.
- **The real fallback, device:** a phone whose driver has Vulkan but no Vulkan
  surface for the activity needs no knob at all — that is what the fallback is
  for. No device run is recorded in this document.

### What OpenGL ES needs from this renderer

The GL backend of `wgpu` is OpenGL ES 3.0+ (on Android) or OpenGL 3.3+ through
EGL (on Linux). The renderer already stays inside that: `Rgba8Unorm` /
`Bgra8Unorm` colour targets, one uniform block, one texture and one sampler per
quad, no storage buffers, no multisampling, no depth or stencil, and
`Features::empty()` with the adapter's own limits. The blend factors are the
ordinary ones (including reverse subtract), so all seven `BlendMode`s work.

What is *not* the same as Vulkan, and worth knowing when a fallback run looks
wrong (the emulator numbers below are from earlier runs and were not repeated for
this document):

- the driver may be a software one (the emulator's GLES is SwiftShader under
  ANGLE), so frames are slower, and a golden recorded on Vulkan differs in a
  handful of pixels of filtering and blending: the emulator's GLES run of the
  16 scenes differs by 0 pixels in four of them (`xp/tilemap`,
  `xp/tilemap_mega`, `xp/viewport`, `xp/viewport_effects`) and by at most 58
  of 307 200 elsewhere, with all 40 `SANITY` checks green. `tests/golden` is
  therefore recorded on Vulkan; the game's own `SANITY` scenes are the pixel
  check on GL;
- `wgpu`'s GL backend has no `CLEAR_TEXTURE`, `TEXTURE_COMPRESSION_*`,
  `MULTI_DRAW_INDIRECT` or polygon modes; none of them is used here;
- on Linux the GL instance is created without a compositor handle
  (`eglGetDisplay` picks the default display); a compositor that then refuses
  the window is reported (`no surface on any backend`) rather than drawn black;
- a GLES driver must render into *user* framebuffers: the game is composed in
  an offscreen target, and bitmaps, snapshots and `Graphics.transition` are
  drawn into textures, so a driver that only rasterizes into the default
  framebuffer (the emulator's `swiftshader_indirect`, see above) shows the
  interface and a black game. That is the driver, not the renderer: the same
  build renders and reads back every pixel test through ANGLE on the same
  device.

## A frame

`crates/susanoo-app/src/render.rs` holds the engine side:

1. `beginFrame(w, h)`: remembers the size and empties the item list.
2. The frame cycle (`crates/susanoo-app/src/frame_host.rs`) walks the scene
   plan and submits, in order, what each element's record describes
   (`MkxpzHostScene`): quads, targets and snapshots. A viewport's clip narrows
   every quad inside it (`render.rs`'s `draw_quad`).
3. `endFrame()`: the items are drawn into an offscreen target — runs of
   consecutive quads sharing a blend mode and a clip become one draw call —
   and `present()` puts the result on the native surface, fitted to it with its
   aspect kept and centred, black around it.

   `present()` answers whether a picture reached the surface. Before the engine
   composed one (`Graphics.repaintWait`'s message box during the start-up) there
   is nothing to present, and `present_picture` returns before acquiring a
   swapchain image: an image acquired and dropped is discarded (wgpu 30), and
   dropping them starved the surface.

The batch is **never** reordered: paint order is the engine's, so merging
happens only between consecutive quads of the same texture and blend mode.

## A surface without a window

On the desktop the picture goes to a `winit` window: `render::attach` proves a
backend can present on it and the window's swapchain is made on the first
present, and only the swapchain goes on a pause (`detach`/`reattach`).

The Compose Android shell has no `winit` loop: a Kotlin `SurfaceView` hands the
game an `ANativeWindow`, and `crates/susanoo-app/src/main_surface.rs` owns that
target. Nothing else about the presenter changes — same device, textures,
frame composition and `Letterbox::fit` geometry; only where the final picture is
presented differs.

- `attach_from_surface(env, surface, width, height, generation)` acquires the
  window's reference, probes the run's backend order with
  `Gpu::for_android_window` (Vulkan first, OpenGL ES when Vulkan gives no
  device or no presentable configuration), and keeps the probed device for the
  first frame. It answers `true` only when a backend accepted the surface.
- `resize(generation, width, height)` keeps the device and reconfigures the
  swapchain for a rotation or a `surfaceChanged`.
- `detach(generation)` drops the swapchain **and** the window reference while
  the platform window still exists; a swapchain must never outlive the
  `ANativeWindow` it presents into.
- Generations must strictly increase. A call about an older (or equal)
  generation changes nothing; a `detach` arriving while that generation's
  attach is still probing cancels it, so a discarded window is never installed.
  A `resize` that overtakes the attach is remembered for the install.

The first `attach` of a process blocks the calling thread while one device is
opened (typically tens to a few hundred milliseconds, seconds on a cold or slow
driver), so the JNI worker makes that call off the Kotlin UI thread. Every
later attach reuses the open device and does not enumerate an adapter or create
a second device, which is what keeps a rotation from rebuilding every texture.

`render::window_size()` reports the native size while one is attached (the
same drawable size the engine reads for its frame and mouse mapping), and the
first-frame gate is unchanged: `present()` returns `false` until the engine
has composed a picture.

### A WASI guest's picture

A game that runs as a WASI reactor (`crates/susanoo-guest`, `wasm_host`) has no
engine thread of its own: its frame boundary is `susanoo_gpu::frame_present`,
and the host that steps it presents the picture. On the standalone Android
application that is the same surface and the same present the native engine
uses — `render::present_guest_frame` (the import's implementation) goes through
`main_surface`'s attachment to the swapchain and puts the game screen on the
`ANativeWindow`; the pixels never go through the CPU. A host without a platform
surface (the libretro core, `examples/run_guest.rs`) still gets `false` from the
import and pulls the picture itself (`frame_sink.rs`, `capture_screen_rgba`),
which is the offscreen path and is unchanged.

Two rules make the guest's surface safe across a pause, a rotation and a
reattach:

- **The probe comes before the guest's device.** While a `main_surface` attach
  is probing a backend for a claimed generation, `render` opens no device of
  its own: the frame that needs one is skipped, and the first frame after the
  probe lands uses the device that was proved to present on this window
  (Vulkan, or OpenGL ES when Vulkan cannot). A guest host must attach the
  surface before it boots the guest (the JNI engine path already waits for an
  attach in flight for exactly this reason). If no probe is waiting at all, the
  guest's `Bitmap.max_size` question still opens the offscreen device — as the
  libretro core does — so a game loads with the device's real texture limit
  instead of the 1024 px guess.
- **A surface that came back gets the last picture.** `render::surface_renewed`
  answers whether the attached target (its generation or its size) is not the
  one the last picture reached, and `render::repaint_guest_frame` presents the
  last composed picture there again — host-driven, without stepping the guest
  and without a readback. It is idempotent: one present per surface change, and
  nothing before a picture exists. Both are in `wasm_host::gpu` for the backends
  that use them (`repaint`, `surface_renewed`). A native engine run is not
  affected: the next frame of its own cycle presents the picture.

So a standalone host's loop presents nothing itself except after a surface
change — the step's own `frame_present` already put the frame on the screen:

```rust
while game.step()? {
    game.mix(&mut audio)?;
    if susanoo::render::surface_renewed() {
        susanoo::render::repaint_guest_frame();
    }
}
```

### Ambilight in the bars (optional)

The black around a fitted picture can carry a soft light in the game's own
colours instead: a low-frequency edge glow. It is a setting
(`launch.ambilight` in `settings.json`, "Ambilight in the bars" in the
library's Graphics section), **on by default** for new settings and existing
files without the option. An explicit off setting is preserved: the bars stay
black and the renderer does no extra work at all.

The bars must be *light*, not a second picture. Nothing of the frame is mapped
into them — no stretched copy, no blurred copy, no stripes, no repeated
texture — so no letter, face or sprite can be read there. The whole detail of
the glow is `letterbox::ZONES` (four) colour averages per edge:

1. **Reduction** (`crates/susanoo-render/shaders/ambilight.wgsl`): the picture
   is reduced to a `ZONES` x `ZONES` grid of wide-area means. Each fragment is
   one slice of the frame (a quarter of its width by a quarter of its height)
   and takes the mean of a jittered 8 x 8 grid of bilinear taps spread over
   that slice — 64 reads per zone, 1024 per frame, into a 4 x 4 texture. A
   wide average is what removes the detail, and the per-zone jitter keeps a
   pattern whose period matches the tap grid (a two-pixel checker is the worst
   case) from biasing every zone the same way. The result estimates the slice's
   true mean to a few percent, which is invisible in a soft glow.
2. **Glow** (`crates/susanoo-render/shaders/letterbox.wgsl`): a bar pixel
   asks the zone grid for the row (top/bottom bar) or column (side bar) of the
   edge it belongs to, at its own position along the picture. The zone grid's
   linear filtering interpolates between the four zones, so the light moves
   smoothly along the edge. The average is then pushed `SATURATION` away from
   its own grey (wide averages wash out), multiplied by `GLOW` and faded by
   `letterbox::fade`: full at the picture's edge, squared down to black at the
   window's border. A picture that keeps its aspect only ever has one pair of
   bars, so the axis a pixel is further outside of decides which edge feeds it.
3. The game quad is then drawn with `Replace` and `clear: None` over the same
   surface. Every pixel inside the picture is therefore the byte the plain
   present path produced, and only the bars change.

The cost is a 4 x 4 reduction (one 16-fragment draw, 64 bilinear reads each)
plus one full-window pipeline draw that reads the zone texture. There is no
readback, no per-frame allocation, no mip chain and no texture the size of the
window; the two pipelines, their uniforms and the 4 x 4 target (format
`Rgba8Unorm`, the one format every backend renders and filters) are made lazily
on the first backdrop a run draws. A window that exactly fits the picture (no
bars), or the feature being off, skips both passes, their pipelines and their
uniforms entirely. The second screen and the library never take this path:
`present_picture(false)` is unchanged, and the panel has its own surface and
device.

The geometry is tested without a GPU (`letterbox::tests`: fit, bars, the
distance and depth of a pixel outside the picture, and the fade) and the passes
offscreen on a real device (`crates/susanoo-render/tests/gpu.rs`):

- off vs on must leave every inside pixel identical, the bars must stop being
  black, and the fade must reach black at the window's border;
- each zone of each edge must show the mean of *its* slice (computed on the CPU
  from the same picture), on all four sides, in a letterboxed and in a
  pillarboxed window;
- white text strokes and a two-pixel checker must arrive in the bar as their
  mean within a few levels, with no pixel-to-pixel detail along the edge — the
  check that fails if the bar is ever a copy again;
- the glow must never brighten outwards, and a second frame must change both
  the picture and the bars, and a window with no bars must be left untouched.

`crates/susanoo-app/src/render_gpu_tests.rs` runs the presenter's own
composition (`Shadow::paint_game_picture`) into an offscreen target, so the
same checks cover the real present path, including a second frame, a resize and
a checker frame. Both are `#[ignore]` tests (they need a GPU adapter), run with
`LD_LIBRARY_PATH=/run/opengl-driver/lib` (see “rs-test-gpu” above); the app's
GPU tests share one device, so they want `--test-threads=1`. Two ignored
fixture tests write PNGs for the eye, not for a gate:
`ambilight_edge_glow_fixtures` (text, checker and four-coloured edges, in both
window shapes) and `ambilight_golden_fixtures` (every golden scene in a
1080x2404 phone window).

## What the engine describes

The drawing contract is `HOST_RENDER` (`render.rs`, a Rust table of function
pointers; it replaced the C header `susanoo-host.h`), called by the frame cycle
(`frame_host.rs`):

- `beginFrame`/`endFrame`, `drawQuad`, `snapshot` (the frame so far, as
  `MKXPZ_RENDER_SNAPSHOT`), `beginTarget`/`endTarget` (quads into a texture, a
  window's base), `keepFrame` and `transition` (`Graphics.freeze` and
  `Graphics.transition`).
- The bitmap operations: `bitmapFill`, `bitmapCopy`, `bitmapBlend`,
  `bitmapGradient`, `bitmapHue`, `bitmapBlur`, `bitmapRadialBlur`.
- `bitmapCreate/Free/Size/Texture/Pixels/Read/Write`: the host owns bitmap
  storage, including CPU images too large for the device. CPU drawing is
  tiled in both dimensions, with overlapping borders for blur; the original
  is kept until the whole operation finishes. CPU blits upload the sampled
  rectangle only, split into source-space tiles if it exceeds the device
  limit, including scaled blits. The bitmap object (`susanoo-ruby`) keeps an id
  and borrowed surface views.
- `uploadTexture`, `freeTexture`, `readTexture`: low-level texture work for
  atlases, snapshots and other render targets.
- `maxTextureSize`: the biggest texture this device takes; a bitmap larger than
  that keeps its pixels in memory and is drawn through copies of it. On Android,
  `Bitmap.max_size` reports the probed device's limit before the renderer draws
  its first frame, so Ruby scripts can safely cache it at load time.

Bitmap object requests use `MkxpzHostBitmap`, not the low-level render
operations directly. `bitmap_host.rs` owns dispatch, taint and invalidation;
`bitmap.rs` owns argument arithmetic, effects and animation;
`bitmap_text.rs` owns layout; `bitmap_child.rs` produces paging copy plans.
Only the host executes those plans on the renderer. No Ruby call or C++
callback is made from Rust.

## Reference

`tests/golden` holds one frame per render scene of the two test games (16
scenes). Every change to the renderer or to a display class must keep all of
them pixel-identical. `tests/golden/check.sh` is the emulator check that compares
them; its last recorded run predates the Kotlin host, so run it again before
quoting a result.

## Historical: the egui layers

Before the engine-only cutover the renderer also painted egui (`ui.rs`, the
library browser and the in-game overlay). That module is gone with `susanoo-ui`;
the Compose host draws those screens now. Its rationale is kept here, because the
layer rule still explains the picture the old overlay produced:

- `ui.rs` (removed) — egui on the same device (`egui-wgpu`); the library browser and the
  in-game overlay are egui frames painted into the same picture.

  There are **two egui contexts** — the library's (the window's loop) and the
  engine's overlay (the pad and the pause menu, on the engine's thread) — and
  each one owns its textures: a `TextureId` only names an image *within* its
  context (every context's font atlas is `Managed(0)`, as large as its own
  glyphs made it). They therefore have a renderer each
  (`render.rs`'s `UiLayer` and `Shadow::ui`) and a pending frame each: one
  `egui_wgpu::Renderer` shared by both applied the pad's first atlas update to
  the library's smaller texture (`Copy of 21 rows (Y 78..97) would end up over
  destination texture bounds of height 64` — a validation error and a garbled
  picture). A picture paints one layer: the library's frame paints
  `UiLayer::Interface`, a game's frame paints `UiLayer::Overlay`. The check is
  `a_layer_s_pending_frame_never_reaches_the_other_layer` in `render.rs`.

