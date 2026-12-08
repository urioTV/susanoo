//! The renderer on a real GPU: draw into an offscreen target, read the pixels
//! back, and check them.
//!
//! These need a device. On NixOS the Vulkan loader lives in the host's driver
//! directory, so run them with `LD_LIBRARY_PATH=/run/opengl-driver/lib`
//! (`rs-test-gpu` in the devshell does that). Without any adapter the tests
//! skip with a message instead of failing, so a machine without a GPU still
//! runs the suite.
//!
//! `SUSANOO_GPU_BACKEND` chooses the API: unset (or `auto`) is Vulkan first and
//! OpenGL ES when Vulkan cannot draw, `gl` runs the whole suite on the fallback,
//! and `VK_DRIVER_FILES=/nonexistent` proves the fallback by taking Vulkan away
//! from a machine that has it.

use std::collections::HashMap;

use susanoo_render::BitmapBlend;
use susanoo_render::BitmapFilter;
use susanoo_render::blend::BlendMode;
use susanoo_render::gpu::Gpu;
use susanoo_render::quad::{Quad, QuadBatch, TextureId};
use susanoo_render::renderer::{Backdrop, Draw, Filter, Renderer, Texture};
use susanoo_render::target::Target;
use susanoo_render::{GLOW, INVERT, Letterbox, NO_BUSH, SATURATION, Transition, ZONES, fade};

const SIZE: u32 = 64;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A device, a target and a renderer, ready to draw.
struct Canvas {
    gpu: Gpu,
    target: Target,
    renderer: Renderer,
    textures: HashMap<TextureId, Texture>,
}

impl Canvas {
    /// A canvas, or `None` when the machine has no GPU adapter at all.
    fn new() -> Option<Self> {
        let gpu = match Gpu::new() {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("skipping: no GPU device ({error})");
                return None;
            }
        };
        eprintln!("testing on: {}", gpu.info.summary());
        let target = Target::new(&gpu, SIZE, SIZE, FORMAT);
        let renderer = Renderer::new(&gpu, 64);
        Some(Self {
            gpu,
            target,
            renderer,
            textures: HashMap::new(),
        })
    }

    /// Uploads a texture under `id`.
    fn texture(&mut self, id: u32, width: u32, height: u32, rgba: &[u8], filter: Filter) {
        let texture = Texture::from_rgba(&self.gpu, width, height, rgba, filter);
        self.textures.insert(TextureId(id), texture);
    }

    /// Draws the batch and reads the result back.
    fn draw(&mut self, batch: &QuadBatch, clear: [f64; 4], blend: BlendMode) -> Pixels {
        self.draw_scissored(batch, Some(clear), blend, None)
    }

    /// Draws the batch, keeping it inside `scissor`, and reads the result back.
    /// `clear: None` keeps what an earlier pass left on the target.
    fn draw_scissored(
        &mut self,
        batch: &QuadBatch,
        clear: Option<[f64; 4]>,
        blend: BlendMode,
        scissor: Option<[u32; 4]>,
    ) -> Pixels {
        self.renderer.draw(
            &self.gpu,
            Draw {
                view: &self.target.view,
                format: FORMAT,
                size: (SIZE, SIZE),
                textures: &self.textures,
                batch,
                clear,
                blend,
                block: "test",
                scissor,
            },
        );
        Pixels {
            width: SIZE,
            data: self.target.read_rgba(&self.gpu),
        }
    }
}

/// A read-back target, with the pixel lookups the tests need.
struct Pixels {
    width: u32,
    data: Vec<u8>,
}

impl Pixels {
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let start = ((y * self.width + x) * 4) as usize;
        [
            self.data[start],
            self.data[start + 1],
            self.data[start + 2],
            self.data[start + 3],
        ]
    }

    /// Asserts a pixel, in bytes, within `tolerance` of `want`.
    fn assert_pixel(&self, x: u32, y: u32, want: [u8; 4], tolerance: i32, what: &str) {
        let got = self.at(x, y);
        let close = got
            .iter()
            .zip(want)
            .all(|(got, want)| (i32::from(*got) - i32::from(want)).abs() <= tolerance);
        assert!(
            close,
            "{what}: pixel ({x}, {y}) is {got:?}, expected {want:?} ±{tolerance}"
        );
    }
}

/// A `width` x `height` texture of one colour.
fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    rgba.iter()
        .copied()
        .cycle()
        .take((width * height * 4) as usize)
        .collect()
}

/// One quad of a texture at `dst`, from `src` (in texels of a `size` texture),
/// tinted `tint`.
fn quad_at(
    texture: u32,
    dst: [f32; 4],
    src: [f32; 4],
    size: [f32; 2],
    tint: [f32; 4],
) -> QuadBatch {
    let mut batch = QuadBatch::new();
    batch.push(
        TextureId(texture),
        Quad::blit(TextureId(texture), dst, src, size).with_tint(tint),
    );
    batch
}

/// One quad of a whole `size` texture over the entire target, with the tone,
/// colour and bush the test wants. A `Quad::blit` starts with all three neutral
/// (`tone` and `color` zero, `NO_BUSH`), so only what is set here changes the
/// texel.
fn shaded(
    texture: u32,
    size: [f32; 2],
    tone: [f32; 4],
    color: [f32; 4],
    bush: [f32; 4],
) -> QuadBatch {
    let mut quad = Quad::whole(
        TextureId(texture),
        [0.0, 0.0, SIZE as f32, SIZE as f32],
        size,
    );
    quad.tone = tone;
    quad.color = color;
    quad.bush = bush;
    let mut batch = QuadBatch::new();
    batch.push(TextureId(texture), quad);
    batch
}

/// The `uv` the shader sees at pixel (`x`, `y`) of a quad covering the whole
/// target: the pixel's centre in 0..1.
fn uv_at(x: u32, y: u32) -> [f32; 2] {
    [
        (x as f32 + 0.5) / SIZE as f32,
        (y as f32 + 0.5) / SIZE as f32,
    ]
}

/// The engine's sprite shader (`shaders/quad.wgsl`, `fs_main`) on the CPU: what
/// one texel should come out as at `uv`, tone, colour and bush applied in the
/// shader's order. The tests compare the GPU against this instead of against
/// numbers worked out by hand.
fn shade(
    texel: [u8; 4],
    uv: [f32; 2],
    tint: [f32; 4],
    tone: [f32; 4],
    color: [f32; 4],
    bush: [f32; 4],
) -> [u8; 4] {
    let frag = texel.map(|channel| f32::from(channel) / 255.0);
    let luma = 0.299 * frag[0] + 0.587 * frag[1] + 0.114 * frag[2];
    // gray towards the luma, then the tone's rgb added, all before the tint.
    let mut rgb = [0.0; 3];
    for channel in 0..3 {
        let toned = frag[channel] * (1.0 - tone[3]) + luma * tone[3] + tone[channel];
        let tinted = toned * tint[channel];
        // The colour is mixed in by its own alpha, after the tint.
        rgb[channel] = tinted * (1.0 - color[3]) + color[channel] * color[3];
    }
    let mut alpha = frag[3] * tint[3];

    let flags = bush[3] as u32;
    if flags & 4 != 0 {
        rgb = rgb.map(|channel| 1.0 - channel);
    }
    let along_x = flags & 1 != 0;
    let under = flags & 2 != 0;
    let across = if along_x { uv[0] } else { uv[1] };
    let along = if along_x { uv[1] } else { uv[0] };
    let below = across < bush[0] * along + bush[1];
    let keep = if below == under { 1.0 } else { 0.0 };
    alpha *= (bush[2] + keep).clamp(0.0, 1.0);

    [
        quantise(rgb[0]),
        quantise(rgb[1]),
        quantise(rgb[2]),
        quantise(alpha),
    ]
}

#[test]
fn a_quad_draws_its_texture_exactly_where_it_is_placed() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    canvas.texture(1, 8, 8, &solid(8, 8, [255, 0, 0, 255]), Filter::Nearest);
    // A 16 x 16 red square at (8, 8).
    let batch = quad_at(
        1,
        [8.0, 8.0, 16.0, 16.0],
        [0.0, 0.0, 8.0, 8.0],
        [8.0, 8.0],
        [1.0; 4],
    );
    let pixels = canvas.draw(&batch, [0.0, 1.0, 0.0, 1.0], BlendMode::Normal);

    // Inside the square: the texture. Just outside: what it cleared to.
    pixels.assert_pixel(8, 8, [255, 0, 0, 255], 2, "top-left corner");
    pixels.assert_pixel(15, 15, [255, 0, 0, 255], 2, "bottom-right pixel inside");
    pixels.assert_pixel(23, 23, [255, 0, 0, 255], 2, "bottom-right corner");
    pixels.assert_pixel(7, 7, [0, 255, 0, 255], 2, "above and left");
    pixels.assert_pixel(24, 24, [0, 255, 0, 255], 2, "below and right");
    pixels.assert_pixel(0, 0, [0, 255, 0, 255], 2, "far corner");
}

#[test]
fn sampling_is_nearest_so_a_scaled_texture_keeps_its_pixels_square() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    // 2 x 2: red, green / blue, white.
    let mut pixels = Vec::new();
    for colour in [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255; 4],
    ] {
        pixels.extend_from_slice(&colour);
    }
    canvas.texture(1, 2, 2, &pixels, Filter::Nearest);
    let batch = quad_at(
        1,
        [0.0, 0.0, 64.0, 64.0],
        [0.0, 0.0, 2.0, 2.0],
        [2.0, 2.0],
        [1.0; 4],
    );
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Normal);

    // Each texel covers a 32 x 32 quadrant; linear filtering would blend
    // along the seams.
    out.assert_pixel(4, 4, [255, 0, 0, 255], 2, "top-left quadrant");
    out.assert_pixel(59, 4, [0, 255, 0, 255], 2, "top-right quadrant");
    out.assert_pixel(4, 59, [0, 0, 255, 255], 2, "bottom-left quadrant");
    out.assert_pixel(59, 59, [255, 255, 255, 255], 2, "bottom-right quadrant");
    // Halfway along a seam is still one colour, not an average of the two.
    out.assert_pixel(31, 4, [255, 0, 0, 255], 2, "left of the vertical seam");
    out.assert_pixel(32, 4, [0, 255, 0, 255], 2, "right of the vertical seam");
}

#[test]
fn the_blend_modes_match_the_engine_arithmetic() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    canvas.texture(1, 4, 4, &solid(4, 4, [255, 255, 255, 128]), Filter::Nearest);
    let batch = quad_at(
        1,
        [0.0, 0.0, 64.0, 64.0],
        [0.0, 0.0, 4.0, 4.0],
        [4.0, 4.0],
        [1.0; 4],
    );
    // A mid-blue background to blend onto.
    let background = [0.25, 0.25, 1.0, 1.0];
    let clear = background.map(f64::from);

    for (mode, what) in [
        (BlendMode::Normal, "normal"),
        (BlendMode::Addition, "addition"),
        (BlendMode::Substraction, "substraction"),
        (BlendMode::KeepDestAlpha, "keep the destination's alpha"),
        (BlendMode::ToneAdd, "a viewport's positive tone"),
        (BlendMode::ToneSubtract, "a viewport's negative tone"),
        (BlendMode::Replace, "no blending"),
    ] {
        let pixels = canvas.draw(&batch, clear, mode);
        let want = mode
            .blend_pixel([1.0, 1.0, 1.0, 128.0 / 255.0], background)
            .map(quantise);
        let got = pixels.at(32, 32);
        let close = got
            .iter()
            .zip(want)
            .all(|(got, want)| (i32::from(*got) - i32::from(want)).abs() <= 3);
        assert!(
            close,
            "{what}: pixel is {got:?}, expected {want:?} (background {background:?})"
        );
    }
}

#[test]
fn a_half_transparent_quad_leaves_the_background_visible() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    canvas.texture(1, 4, 4, &solid(4, 4, [255, 0, 0, 255]), Filter::Nearest);
    // Tinting the quad to half opacity, as `Sprite#opacity = 128` does.
    let batch = quad_at(
        1,
        [0.0, 0.0, 64.0, 64.0],
        [0.0, 0.0, 4.0, 4.0],
        [4.0, 4.0],
        [1.0, 1.0, 1.0, 128.0 / 255.0],
    );
    let out = canvas.draw(&batch, [0.0, 0.0, 1.0, 1.0], BlendMode::Normal);
    // Half red over blue: (128, 0, 128).
    out.assert_pixel(
        32,
        32,
        [128, 0, 128, 255],
        4,
        "half-transparent red on blue",
    );
}

#[test]
fn a_rotated_quad_turns_around_its_origin() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    canvas.texture(1, 8, 8, &solid(8, 8, [255, 255, 0, 255]), Filter::Nearest);
    // A 32 x 32 square centred on the target, turned a quarter turn.
    let mut batch = QuadBatch::new();
    batch.push(
        TextureId(1),
        Quad::blit(
            TextureId(1),
            [16.0, 16.0, 32.0, 32.0],
            [0.0, 0.0, 8.0, 8.0],
            [8.0, 8.0],
        )
        .with_rotation(std::f32::consts::FRAC_PI_4, [16.0, 16.0]),
    );
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Normal);
    // The centre is covered, and so is the diamond's tip half a diagonal away.
    out.assert_pixel(32, 32, [255, 255, 0, 255], 2, "centre");
    out.assert_pixel(32, 10, [255, 255, 0, 255], 2, "top of the diamond");
    out.assert_pixel(10, 32, [255, 255, 0, 255], 2, "left of the diamond");
    // The square's own corners are now outside the diamond.
    out.assert_pixel(18, 18, [0, 0, 0, 0], 2, "vacated corner");
    out.assert_pixel(46, 46, [0, 0, 0, 0], 2, "vacated corner");
}

#[test]
fn a_mirrored_quad_draws_inside_its_own_rectangle() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    canvas.texture(1, 8, 8, &solid(8, 8, [0, 255, 255, 255]), Filter::Nearest);
    // Negative width, as a sprite with a negative zoom is drawn.
    let batch = quad_at(
        1,
        [40.0, 8.0, -16.0, 16.0],
        [0.0, 0.0, 8.0, 8.0],
        [8.0, 8.0],
        [1.0; 4],
    );
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Normal);
    out.assert_pixel(
        24,
        8,
        [0, 255, 255, 255],
        2,
        "the mirrored rectangle's top-left",
    );
    out.assert_pixel(39, 23, [0, 255, 255, 255], 2, "its bottom-right");
    out.assert_pixel(41, 8, [0, 0, 0, 0], 2, "just past it");
}

#[test]
fn quads_paint_in_the_order_they_were_added_whatever_their_textures() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    // Two textures whose ids sort the "wrong" way round: the red one is 2 and
    // is added first, the blue one is 1 and covers half of it. Grouping quads
    // by texture would put the blue one underneath.
    canvas.texture(2, 4, 4, &solid(4, 4, [255, 0, 0, 255]), Filter::Nearest);
    canvas.texture(1, 4, 4, &solid(4, 4, [0, 0, 255, 255]), Filter::Nearest);

    let mut batch = QuadBatch::new();
    batch.push(
        TextureId(2),
        Quad::whole(TextureId(2), [0.0, 0.0, 64.0, 64.0], [4.0, 4.0]),
    );
    batch.push(
        TextureId(1),
        Quad::whole(TextureId(1), [32.0, 0.0, 32.0, 64.0], [4.0, 4.0]),
    );
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Normal);

    out.assert_pixel(8, 32, [255, 0, 0, 255], 2, "left half, the red quad alone");
    out.assert_pixel(
        56,
        32,
        [0, 0, 255, 255],
        2,
        "right half, blue painted later",
    );
}

#[test]
fn a_scissor_keeps_quads_inside_it() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    canvas.texture(1, 4, 4, &solid(4, 4, [255, 255, 255, 255]), Filter::Nearest);
    // An opaque white quad over the whole target, cut down to the middle.
    let batch = quad_at(
        1,
        [0.0, 0.0, 64.0, 64.0],
        [0.0, 0.0, 4.0, 4.0],
        [4.0, 4.0],
        [1.0; 4],
    );
    let out = canvas.draw_scissored(
        &batch,
        Some([0.0, 0.0, 0.0, 1.0]),
        BlendMode::Normal,
        Some([16, 16, 32, 32]),
    );

    // Inside the rectangle the quad is white; the pixels just past each of its
    // edges are what the pass cleared to, as if the quad were not there.
    out.assert_pixel(32, 32, [255, 255, 255, 255], 2, "inside the scissor");
    out.assert_pixel(
        16,
        16,
        [255, 255, 255, 255],
        2,
        "the rectangle's top-left corner",
    );
    out.assert_pixel(
        47,
        47,
        [255, 255, 255, 255],
        2,
        "the rectangle's bottom-right corner",
    );
    out.assert_pixel(15, 32, [0, 0, 0, 255], 2, "left of the scissor");
    out.assert_pixel(48, 32, [0, 0, 0, 255], 2, "right of the scissor");
    out.assert_pixel(32, 15, [0, 0, 0, 255], 2, "above the scissor");
    out.assert_pixel(32, 48, [0, 0, 0, 255], 2, "below the scissor");
}

#[test]
fn an_empty_scissor_draws_nothing() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    canvas.texture(1, 4, 4, &solid(4, 4, [255, 255, 255, 255]), Filter::Nearest);
    // The same opaque white quad over the whole target as the test above.
    let batch = quad_at(
        1,
        [0.0, 0.0, 64.0, 64.0],
        [0.0, 0.0, 4.0, 4.0],
        [4.0, 4.0],
        [1.0; 4],
    );
    // Black first, so `clear: None` leaves the quad as the only thing that
    // could have painted the target.
    let _ = canvas.draw(&QuadBatch::new(), [0.0, 0.0, 0.0, 1.0], BlendMode::Normal);
    let out = canvas.draw_scissored(&batch, None, BlendMode::Normal, Some([0, 0, 0, 0]));

    // A zero-sized scissor hides every quad, and drawing with one must not
    // panic inside the renderer (an empty scissor rect is not valid there).
    out.assert_pixel(0, 0, [0, 0, 0, 255], 2, "corner");
    out.assert_pixel(32, 32, [0, 0, 0, 255], 2, "middle");
    out.assert_pixel(63, 63, [0, 0, 0, 255], 2, "far corner");
}

#[test]
fn tone_adds_and_grays_like_the_engine() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    // Orange, half way to its luma, then a tone that lifts green and blue and
    // pulls red down (-0.2, 0.1, 0.3, 0.5).
    let texel = [200, 100, 50, 255];
    canvas.texture(1, 4, 4, &solid(4, 4, texel), Filter::Nearest);
    let tone = [-0.2, 0.1, 0.3, 0.5];
    let batch = shaded(1, [4.0, 4.0], tone, [0.0; 4], NO_BUSH);
    // Replace, so the shader's output is what lands, unblended.
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Replace);

    let want = shade(texel, uv_at(32, 32), [1.0; 4], tone, [0.0; 4], NO_BUSH);
    out.assert_pixel(32, 32, want, 3, "gray half way, then the tone's rgb");
}

#[test]
fn color_is_mixed_in_by_its_alpha() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    // Blue, with half-opaque red mixed in.
    let texel = [0, 0, 255, 255];
    canvas.texture(1, 4, 4, &solid(4, 4, texel), Filter::Nearest);
    let color = [1.0, 0.0, 0.0, 0.5];
    let batch = shaded(1, [4.0, 4.0], [0.0; 4], color, NO_BUSH);
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Replace);

    let want = shade(texel, uv_at(32, 32), [1.0; 4], [0.0; 4], color, NO_BUSH);
    out.assert_pixel(32, 32, want, 3, "half red mixed into blue");

    // The tint's alpha reaches the output too, as `Sprite#opacity` needs it:
    // Replace keeps whatever alpha the shader wrote.
    let tint = [1.0, 1.0, 1.0, 0.5];
    let batch = quad_at(
        1,
        [0.0, 0.0, SIZE as f32, SIZE as f32],
        [0.0, 0.0, 4.0, 4.0],
        [4.0, 4.0],
        tint,
    );
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Replace);

    let want = shade(texel, uv_at(32, 32), tint, [0.0; 4], [0.0; 4], NO_BUSH);
    out.assert_pixel(32, 32, want, 3, "a half-opaque tint halves the alpha");
}

#[test]
fn invert_flips_the_colour() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let texel = [200, 100, 50, 255];
    canvas.texture(1, 4, 4, &solid(4, 4, texel), Filter::Nearest);
    let bush = [0.0, 0.0, 1.0, INVERT];
    let batch = shaded(1, [4.0, 4.0], [0.0; 4], [0.0; 4], bush);
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Replace);

    let want = shade(texel, uv_at(32, 32), [1.0; 4], [0.0; 4], [0.0; 4], bush);
    out.assert_pixel(32, 32, want, 3, "each channel turned inside out");
}

#[test]
fn the_bush_hides_the_lower_part() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let texel = [10, 200, 30, 255];
    canvas.texture(1, 4, 4, &solid(4, 4, texel), Filter::Nearest);
    // Along y (flags 0, so `under` is clear), slope 0, intercept 0.5, opacity
    // 0: what keeps its alpha is whatever the opacity would have cut off.
    let bush = [0.0, 0.5, 0.0, 0.0];
    let batch = shaded(1, [4.0, 4.0], [0.0; 4], [0.0; 4], bush);
    let out = canvas.draw(&batch, [0.0; 4], BlendMode::Replace);

    // Strictly from the shader: `below` is uv.y < 0.5, `under` is false, so a
    // pixel whose uv.y is below the line gets `keep = 0` and loses its alpha.
    for y in [16, 48] {
        let want = shade(texel, uv_at(32, y), [1.0; 4], [0.0; 4], [0.0; 4], bush);
        let what = if y < 32 {
            "above the bush line"
        } else {
            "below the bush line"
        };
        out.assert_pixel(32, y, want, 3, what);
    }
    assert_eq!(
        out.at(32, 16)[3],
        0,
        "above the line the opacity of 0 removes the alpha"
    );
    assert_eq!(out.at(32, 48)[3], 255, "below the line the alpha stays");
}

/// A device, a target and a [`Transition`] to draw with: a `SIZE`-square frozen
/// scene, the current one, and the target they cross-fade into.
struct Fade {
    gpu: Gpu,
    target: Target,
    transition: Transition,
    frozen: Texture,
    current: Texture,
}

impl Fade {
    /// A transition between two solid-colour scenes, or `None` when the machine
    /// has no GPU adapter at all.
    fn new(frozen: [u8; 4], current: [u8; 4]) -> Option<Self> {
        let gpu = match Gpu::new() {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("skipping: no GPU device ({error})");
                return None;
            }
        };
        eprintln!("testing on: {}", gpu.info.summary());
        let scene = |rgba: [u8; 4]| {
            Texture::from_rgba(&gpu, SIZE, SIZE, &solid(SIZE, SIZE, rgba), Filter::Nearest)
        };
        Some(Self {
            target: Target::new(&gpu, SIZE, SIZE, FORMAT),
            transition: Transition::new(&gpu),
            frozen: scene(frozen),
            current: scene(current),
            gpu,
        })
    }

    /// Draws one frame of the transition and reads the target back.
    fn draw(&mut self, map: Option<&Texture>, prog: f32, vague: f32) -> Pixels {
        self.transition.draw(
            &self.gpu,
            &self.target.view,
            FORMAT,
            (SIZE, SIZE),
            &self.frozen,
            &self.current,
            map,
            prog,
            vague,
        );
        Pixels {
            width: SIZE,
            data: self.target.read_rgba(&self.gpu),
        }
    }
}

/// `mix(old, new, t)` in 8-bit bytes, as the shader's `mix` lands in the target.
fn mix_scenes(old: [u8; 4], new: [u8; 4], t: f32) -> [u8; 4] {
    std::array::from_fn(|channel| {
        let old = f32::from(old[channel]) / 255.0;
        let new = f32::from(new[channel]) / 255.0;
        quantise(old * (1.0 - t) + new * t)
    })
}

/// mkxp-z's `trans.frag`: how much of the frozen scene a pixel keeps, from its
/// transition map's red channel.
fn map_alpha(trans_v: f32, prog: f32, vague: f32) -> f32 {
    let clamped = trans_v.clamp(prog, prog + vague);
    if vague > 0.0 {
        (clamped - prog) / vague
    } else {
        0.0
    }
}

#[test]
fn a_plain_transition_fades_from_the_frozen_scene() {
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let Some(mut fade) = Fade::new(red, blue) else {
        return;
    };

    // No map: every pixel fades together, red to blue through purple.
    for (prog, want, what) in [
        (0.0, red, "the frozen scene alone"),
        (0.5, [128, 0, 128, 255], "half way: red and blue mixed"),
        (1.0, blue, "the current scene alone"),
    ] {
        let out = fade.draw(None, prog, 0.1);
        // The same everywhere: the frozen scene is the whole target, so the
        // map slot holding the current scene changes nothing.
        for (x, y) in [(0, 0), (32, 32), (63, 63)] {
            out.assert_pixel(x, y, want, 3, what);
        }
        // And the shader agrees with `mix` on the CPU.
        assert_eq!(want, mix_scenes(red, blue, prog), "{what}");
    }
}

#[test]
fn a_transition_map_reveals_where_it_is_dark_first() {
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let Some(mut fade) = Fade::new(red, blue) else {
        return;
    };
    // A 2 x 1 map stretched over the whole target: its left texel is 0 (dark,
    // so that half is revealed first), its right one 255 (last).
    let map = Texture::from_rgba(
        &fade.gpu,
        2,
        1,
        &[0, 0, 0, 255, 255, 0, 0, 255],
        Filter::Nearest,
    );
    let (prog, vague) = (0.5, 0.1);
    let out = fade.draw(Some(&map), prog, vague);

    // Left: 0 clamps up to `prog`, so nothing is left to fade and the current
    // scene shows. Right: 1 clamps to `prog + vague`, so the frozen one does.
    // With a map the mix runs from the current scene (`alpha` 0) towards the
    // frozen one.
    for (x, trans_v, want, what) in [
        (16, 0.0, blue, "the dark left half"),
        (48, 1.0, red, "the bright right half"),
    ] {
        let alpha = map_alpha(trans_v, prog, vague);
        out.assert_pixel(x, 32, mix_scenes(blue, red, alpha), 3, what);
        out.assert_pixel(x, 32, want, 3, what);
    }
    // The two halves are complete, so the map really did split the screen.
    assert_eq!(
        out.at(16, 32),
        blue,
        "the dark half has revealed the current scene"
    );
    assert_eq!(
        out.at(48, 32),
        red,
        "the bright half still shows the frozen one"
    );
}

/// A float channel as the 8-bit target stores it, rounded.
fn quantise(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A device and a [`BitmapBlend`] to blit with: the destination and the source
/// are plain `Texture`s, the way the engine holds its bitmaps.
struct Blitter {
    gpu: Gpu,
    blend: BitmapBlend,
}

impl Blitter {
    /// A blitter, or `None` when the machine has no GPU adapter at all.
    fn new() -> Option<Self> {
        let gpu = match Gpu::new() {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("skipping: no GPU device ({error})");
                return None;
            }
        };
        eprintln!("testing on: {}", gpu.info.summary());
        Some(Self {
            blend: BitmapBlend::new(&gpu),
            gpu,
        })
    }

    /// Blits `src` of `source` onto `dst` of `target` and reads the destination
    /// bitmap back, the way `Bitmap#blt` leaves it for the next draw.
    fn draw(
        &mut self,
        target: &Texture,
        dst: [f32; 4],
        source: &Texture,
        src: [f32; 4],
        opacity: f32,
        smooth: bool,
    ) -> Pixels {
        self.blend
            .draw(&self.gpu, target, dst, source, src, opacity, smooth);
        Pixels {
            width: target.width,
            data: read_texture(&self.gpu, target),
        }
    }
}

/// Reads a whole [`Texture`] back as RGBA8 rows, top first.
///
/// Every texture the renderer makes is `Rgba8Unorm` and `COPY_SRC`, so this is
/// the [`Target::read_rgba`] read-back without the format swapping.
fn read_texture(gpu: &Gpu, texture: &Texture) -> Vec<u8> {
    let bytes_per_row = texture.width * 4;
    // wgpu requires rows to be a multiple of COPY_BYTES_PER_ROW_ALIGNMENT.
    let padded = bytes_per_row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("susanoo bitmap blend readback"),
        size: u64::from(padded) * u64::from(texture.height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("susanoo bitmap blend readback"),
        });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(texture.height),
            },
        },
        wgpu::Extent3d {
            width: texture.width,
            height: texture.height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit(Some(encoder.finish()));

    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    match receiver.recv() {
        Ok(Ok(())) => {}
        _ => return Vec::new(),
    }

    let Ok(data) = slice.get_mapped_range() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity((bytes_per_row * texture.height) as usize);
    for row in 0..texture.height {
        let start = (row * padded) as usize;
        out.extend_from_slice(&data[start..start + bytes_per_row as usize]);
    }
    drop(data);
    buffer.unmap();
    out
}

/// mkxp-z's `bitmapBlit.frag` on the CPU: what one destination pixel becomes
/// when `src` is blitted onto it at `opacity`. The destination is the bitmap's
/// own pixel, before the draw.
fn rmxp_blend(src: [u8; 4], dst: [u8; 4], opacity: f32) -> [u8; 4] {
    let unit = |value: u8| f32::from(value) / 255.0;
    let src = src.map(unit);
    let dst = dst.map(unit);
    let co1 = src[3] * opacity;
    let co2 = dst[3] * (1.0 - co1);
    let res_a = co1 + co2;
    let rgb: [f32; 3] = if res_a == 0.0 {
        [src[0], src[1], src[2]]
    } else {
        std::array::from_fn(|channel| (co1 * src[channel] + co2 * dst[channel]) / res_a)
    };
    [
        quantise(rgb[0]),
        quantise(rgb[1]),
        quantise(rgb[2]),
        quantise(res_a),
    ]
}

/// A destination bitmap of one colour and a source bitmap of another, both
/// uploaded, for the blit tests below.
fn bitmaps(gpu: &Gpu, dst: [u8; 4], src: [u8; 4]) -> (Texture, Texture) {
    let target = Texture::from_rgba(gpu, SIZE, SIZE, &solid(SIZE, SIZE, dst), Filter::Nearest);
    let source = Texture::from_rgba(gpu, 8, 8, &solid(8, 8, src), Filter::Nearest);
    (target, source)
}

#[test]
fn rmxp_blend_over_opaque_keeps_it_opaque() {
    let Some(mut blitter) = Blitter::new() else {
        return;
    };
    // Opaque blue destination, half-transparent red source at full opacity.
    let (dst, src) = ([0, 0, 255, 255], [255, 0, 0, 128]);
    let (target, source) = bitmaps(&blitter.gpu, dst, src);
    let out = blitter.draw(
        &target,
        [8.0, 8.0, 16.0, 16.0],
        &source,
        [0.0, 0.0, 8.0, 8.0],
        1.0,
        false,
    );

    let want = rmxp_blend(src, dst, 1.0);
    assert_eq!(want[3], 255, "a half-transparent source keeps 1.0 alpha");
    out.assert_pixel(16, 16, want, 3, "half red blended onto opaque blue");
    // The destination's alpha was full, so the result is too — this is what
    // makes the blit usable as a layer an opaque bitmap is painted onto.
    assert_eq!(out.at(16, 16)[3], 255, "an opaque destination stays opaque");
    out.assert_pixel(9, 9, want, 3, "the whole rectangle got the same blend");
}

#[test]
fn rmxp_blend_onto_transparent_takes_the_source_colour() {
    let Some(mut blitter) = Blitter::new() else {
        return;
    };
    // Nothing under the source at all: `res.a` is the source's alpha alone, so
    // the division cancels and the colour is the source's own.
    let (dst, src) = ([0, 0, 0, 0], [200, 100, 50, 128]);
    let (target, source) = bitmaps(&blitter.gpu, dst, src);
    let out = blitter.draw(
        &target,
        [8.0, 8.0, 16.0, 16.0],
        &source,
        [0.0, 0.0, 8.0, 8.0],
        1.0,
        false,
    );

    let want = rmxp_blend(src, dst, 1.0);
    out.assert_pixel(16, 16, want, 3, "the CPU's arithmetic");
    out.assert_pixel(
        16,
        16,
        [200, 100, 50, 128],
        3,
        "the source colour and alpha",
    );
    let got = out.at(16, 16);
    assert_eq!(got[3], 128, "the alpha is the source's, not 255: {got:?}");
    for (channel, want) in got.iter().zip(src) {
        assert!(
            (i32::from(*channel) - i32::from(want)).abs() <= 1,
            "pixel is {got:?}, expected the source colour {src:?}"
        );
    }
}

#[test]
fn rmxp_blend_with_half_opacity() {
    let Some(mut blitter) = Blitter::new() else {
        return;
    };
    // A half-transparent blue destination, an opaque red source at half
    // opacity: `co1` is 0.5, `co2` the destination's own weight.
    let (dst, src) = ([0, 0, 255, 128], [255, 0, 0, 255]);
    let (target, source) = bitmaps(&blitter.gpu, dst, src);
    let out = blitter.draw(
        &target,
        [8.0, 8.0, 16.0, 16.0],
        &source,
        [0.0, 0.0, 8.0, 8.0],
        0.5,
        false,
    );

    let want = rmxp_blend(src, dst, 0.5);
    out.assert_pixel(16, 16, want, 3, "half opacity over half blue");
    let got = out.at(16, 16);
    // Red now outweighs blue, and the alpha grew past the destination's.
    assert!(got[0] > got[2], "red should outweigh blue: {got:?}");
    assert!(
        (i32::from(got[3]) - i32::from(want[3])).abs() <= 3,
        "pixel is {got:?}, expected alpha {}",
        want[3]
    );
}

#[test]
fn rmxp_blend_only_touches_the_destination_rect() {
    let Some(mut blitter) = Blitter::new() else {
        return;
    };
    // An opaque destination and an opaque source, so anything the draw wrote
    // outside the rectangle would be obvious.
    let (dst, src) = ([10, 20, 30, 255], [255, 0, 0, 255]);
    let (target, source) = bitmaps(&blitter.gpu, dst, src);
    let out = blitter.draw(
        &target,
        [8.0, 8.0, 16.0, 16.0],
        &source,
        [0.0, 0.0, 8.0, 8.0],
        1.0,
        false,
    );

    let want = rmxp_blend(src, dst, 1.0);
    for (x, y) in [(8, 8), (23, 23), (16, 16)] {
        out.assert_pixel(x, y, want, 3, "inside the destination rectangle");
    }
    // Outside it the bitmap is exactly what it was, scissor and all.
    for (x, y) in [(0, 0), (7, 8), (24, 8), (8, 24), (63, 63)] {
        out.assert_pixel(x, y, dst, 0, "outside the destination rectangle");
    }
}

/// mkxp-z's `hue.frag` on the CPU: the GLSL `rgb2hsv`/`hsv2rgb` pair, with the
/// hue turned and the alpha passed through. The shader works in `f32`, so this
/// does too, and the same steps in the same order leave the same rounding.
fn hue_change(pixel: [u8; 4], adjust: f32) -> [u8; 4] {
    let unit = |value: u8| f32::from(value) / 255.0;
    let colour = [unit(pixel[0]), unit(pixel[1]), unit(pixel[2])];
    let mut hsv = rgb2hsv(colour);
    hsv[0] += adjust;
    let rgb = hsv2rgb(hsv);
    [
        quantise(rgb[0]),
        quantise(rgb[1]),
        quantise(rgb[2]),
        pixel[3],
    ]
}

/// GLSL `step(edge, x)`: 0 while `x` is below `edge`, then 1.
fn step(edge: f32, x: f32) -> f32 {
    if x < edge { 0.0 } else { 1.0 }
}

/// GLSL `mix(a, b, t)` with one scalar `t` for every component.
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

/// GLSL `mix(a, b, t)` over a `vec4`, with one scalar `t`.
fn mix4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|channel| mix(a[channel], b[channel], t))
}

/// GLSL `fract(x)`: `x` minus its floor, so always in 0..1 (`f32::fract` is
/// the truncating kind instead).
fn fract(x: f32) -> f32 {
    x - x.floor()
}

fn rgb2hsv(c: [f32; 3]) -> [f32; 3] {
    // K = (0, -1/3, 2/3, -1), as in the shader.
    let (k_x, k_y, k_z, k_w) = (0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    // p = mix(vec4(c.bg, K.wz), vec4(c.gb, K.xy), step(c.b, c.g))
    let p = mix4(
        [c[2], c[1], k_w, k_z],
        [c[1], c[2], k_x, k_y],
        step(c[2], c[1]),
    );
    // q = mix(vec4(p.xyw, c.r), vec4(c.r, p.yzx), step(p.x, c.r))
    let q = mix4(
        [p[0], p[1], p[3], c[0]],
        [c[0], p[1], p[2], p[0]],
        step(p[0], c[0]),
    );
    let d = q[0] - q[3].min(q[1]);
    let eps = 1.0e-10;
    [
        (q[2] + (q[3] - q[1]) / (6.0 * d + eps)).abs(),
        d / (q[0] + eps),
        q[0],
    ]
}

fn hsv2rgb(c: [f32; 3]) -> [f32; 3] {
    // K = (1, 2/3, 1/3, 3), as in the shader.
    let k = [1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0];
    std::array::from_fn(|channel| {
        // p = abs(fract(c.x + K.xyz) * 6 - K.w)
        let p = (fract(c[0] + k[channel]) * 6.0 - k[3]).abs();
        c[2] * mix(k[0], (p - k[0]).clamp(0.0, 1.0), c[1])
    })
}

/// One pass of `Bitmap#blur` on the CPU: every pixel becomes the average of
/// itself and its two neighbours along `horizontal`, the neighbours clamped to
/// the edge.
fn blur_pass(pixels: &[[u8; 4]], width: u32, height: u32, horizontal: bool) -> Vec<[u8; 4]> {
    let at = |x: i64, y: i64| -> [u8; 4] {
        let x = x.clamp(0, i64::from(width) - 1) as u32;
        let y = y.clamp(0, i64::from(height) - 1) as u32;
        pixels[(y * width + x) as usize]
    };
    let mut out = Vec::with_capacity(pixels.len());
    for y in 0..height {
        for x in 0..width {
            let (x, y) = (i64::from(x), i64::from(y));
            let taps = if horizontal {
                [at(x - 1, y), at(x, y), at(x + 1, y)]
            } else {
                [at(x, y - 1), at(x, y), at(x, y + 1)]
            };
            // In 0..1, as the shader's `textureLoad` hands the taps over, so
            // `quantise` rounds the same way the 8-bit store does.
            out.push(std::array::from_fn(|channel| {
                let sum: f32 = taps.iter().map(|tap| f32::from(tap[channel]) / 255.0).sum();
                quantise(sum / 3.0)
            }));
        }
    }
    out
}

/// `Bitmap#blur` on the CPU: the horizontal pass, then the vertical one over
/// what it left. Each pass lands in an 8-bit texture on the GPU, so the values
/// are quantised between the two.
fn blur(pixels: &[[u8; 4]], width: u32, height: u32) -> Vec<[u8; 4]> {
    let horizontal = blur_pass(pixels, width, height, true);
    blur_pass(&horizontal, width, height, false)
}

/// A device and a [`BitmapFilter`] to run the whole-bitmap filters with: the
/// bitmap is a plain `Texture`, the way the engine holds one.
struct Effects {
    gpu: Gpu,
    filter: BitmapFilter,
}

impl Effects {
    /// A filter, or `None` when the machine has no GPU adapter at all.
    fn new() -> Option<Self> {
        let gpu = match Gpu::new() {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("skipping: no GPU device ({error})");
                return None;
            }
        };
        eprintln!("testing on: {}", gpu.info.summary());
        Some(Self {
            filter: BitmapFilter::new(&gpu),
            gpu,
        })
    }

    /// A bitmap of `pixels`, row by row.
    fn texture(&self, width: u32, height: u32, pixels: &[[u8; 4]]) -> Texture {
        assert_eq!(pixels.len(), (width * height) as usize);
        let rgba: Vec<u8> = pixels.iter().flatten().copied().collect();
        Texture::from_rgba(&self.gpu, width, height, &rgba, Filter::Nearest)
    }

    /// Turns the bitmap's hue and reads it back, the way `Bitmap#hue_change`
    /// leaves it.
    fn hue(&mut self, texture: &Texture, adjust: f32) -> Pixels {
        self.filter.hue(&self.gpu, texture, adjust);
        Pixels {
            width: texture.width,
            data: read_texture(&self.gpu, texture),
        }
    }

    /// Blurs the bitmap and reads it back, the way `Bitmap#blur` leaves it.
    fn blur(&mut self, texture: &Texture) -> Pixels {
        self.filter.blur(&self.gpu, texture);
        Pixels {
            width: texture.width,
            data: read_texture(&self.gpu, texture),
        }
    }
}

#[test]
fn hue_turns_red_to_green_at_a_third() {
    let Some(mut effects) = Effects::new() else {
        return;
    };
    // Opaque red and the same red at half alpha: a full turn of the hue takes
    // red to green, and the alpha is the bitmap's own, untouched.
    let pixels = [[255, 0, 0, 255], [255, 0, 0, 128]];
    let texture = effects.texture(2, 1, &pixels);
    let out = effects.hue(&texture, 1.0 / 3.0);

    out.assert_pixel(0, 0, [0, 255, 0, 255], 3, "red turned a third of a turn");
    out.assert_pixel(
        0,
        0,
        hue_change(pixels[0], 1.0 / 3.0),
        3,
        "the CPU's arithmetic",
    );
    out.assert_pixel(1, 0, [0, 255, 0, 128], 3, "half-transparent red turned");
    assert_eq!(
        out.at(1, 0)[3],
        128,
        "hue_change leaves the alpha alone: {:?}",
        out.at(1, 0)
    );
}

#[test]
fn hue_leaves_grey_alone() {
    let Some(mut effects) = Effects::new() else {
        return;
    };
    // Grey has no hue to turn: `hsv2rgb` multiplies the hue's own contribution
    // by the saturation, which is zero, so only the value comes back.
    let grey = [128, 128, 128, 255];
    let texture = effects.texture(1, 1, &[grey]);
    let out = effects.hue(&texture, 0.25);

    out.assert_pixel(0, 0, grey, 3, "grey keeps its value whatever the hue");
    out.assert_pixel(0, 0, hue_change(grey, 0.25), 0, "the CPU agrees exactly");
}

#[test]
fn blur_averages_three_neighbours_each_way() {
    let Some(mut effects) = Effects::new() else {
        return;
    };
    // A single white pixel on transparent black: the horizontal pass spreads it
    // over its row, the vertical one over its column.
    let (width, height) = (5, 5);
    let mut pixels = vec![[0, 0, 0, 0]; (width * height) as usize];
    pixels[(2 * width + 2) as usize] = [255, 255, 255, 255];
    let texture = effects.texture(width, height, &pixels);
    let out = effects.blur(&texture);

    let want = blur(&pixels, width, height);
    for y in 0..height {
        for x in 0..width {
            out.assert_pixel(
                x,
                y,
                want[(y * width + x) as usize],
                3,
                "the CPU's two passes",
            );
        }
    }
    // The white pixel is dimmed, not kept: the taps beside it were transparent.
    assert!(
        out.at(2, 2)[0] < 128,
        "the middle should be diluted, is {:?}",
        out.at(2, 2)
    );
    out.assert_pixel(0, 0, [0, 0, 0, 0], 0, "the far corner stays empty");
}

#[test]
fn blur_clamps_at_the_edges() {
    let Some(mut effects) = Effects::new() else {
        return;
    };
    // One row of three primaries: the left pixel repeats itself as its missing
    // left neighbour instead of reading transparent black beyond the edge, and
    // likewise on the right. A one-row bitmap keeps its vertical pass neutral.
    let pixels = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
    let texture = effects.texture(3, 1, &pixels);
    let out = effects.blur(&texture);

    let want = blur(&pixels, 3, 1);
    for (x, want) in want.iter().enumerate() {
        out.assert_pixel(x as u32, 0, *want, 3, "the CPU's clamped passes");
    }
    // The edge pixel keeps its own weight twice: 255 * 2/3, not 255 / 3.
    assert!(
        out.at(0, 0)[0] > out.at(1, 0)[0],
        "a clamped edge is brighter than the middle: {:?} vs {:?}",
        out.at(0, 0),
        out.at(1, 0)
    );
}

/* ---- the letterbox ambilight backdrop ---------------------------------- */

const PICTURE_WIDTH: u32 = 32;
const PICTURE_HEIGHT: u32 = 16;

/// A picture whose every texel differs from its neighbours, so a bar cannot be
/// one flat sample by accident. `frame` changes the blue channel, which makes a
/// second frame distinguishable from the first.
fn picture(frame: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((PICTURE_WIDTH * PICTURE_HEIGHT * 4) as usize);
    for y in 0..PICTURE_HEIGHT {
        for x in 0..PICTURE_WIDTH {
            let red = (x * 7 + frame * 3) as u8;
            let green = (y * 13 + 20) as u8;
            let blue = (frame * 80 + 10) as u8;
            pixels.extend_from_slice(&[red, green, blue, 255]);
        }
    }
    pixels
}

/// The present path into `view`, offscreen: an optional backdrop pass, then
/// the game quad with `Replace`, exactly as `render.rs` composes it.
fn compose(
    gpu: &Gpu,
    renderer: &mut Renderer,
    view: &wgpu::TextureView,
    size: (u32, u32),
    textures: &HashMap<TextureId, Texture>,
    picture: TextureId,
    ambilight: bool,
) {
    compose_sized(
        gpu,
        renderer,
        view,
        size,
        textures,
        picture,
        (PICTURE_WIDTH, PICTURE_HEIGHT),
        ambilight,
    );
}

/// [`compose`] for a picture of any size (the fixtures use game-sized ones).
#[allow(clippy::too_many_arguments)]
fn compose_sized(
    gpu: &Gpu,
    renderer: &mut Renderer,
    view: &wgpu::TextureView,
    size: (u32, u32),
    textures: &HashMap<TextureId, Texture>,
    picture: TextureId,
    picture_size: (u32, u32),
    ambilight: bool,
) {
    let layout = Letterbox::fit([picture_size.0, picture_size.1], [size.0, size.1]);
    let backdrop = ambilight && layout.has_bars();
    if backdrop {
        renderer.draw_backdrop(
            gpu,
            Backdrop {
                view,
                format: FORMAT,
                size,
                textures,
                picture,
                layout,
                clear: [0.0, 0.0, 0.0, 1.0],
                block: "test backdrop",
            },
        );
    }
    let mut batch = QuadBatch::new();
    batch.push(
        picture.smooth(),
        Quad::blit(
            picture,
            layout.dst,
            [0.0, 0.0, picture_size.0 as f32, picture_size.1 as f32],
            [picture_size.0 as f32, picture_size.1 as f32],
        ),
    );
    renderer.draw(
        gpu,
        Draw {
            view,
            format: FORMAT,
            size,
            textures,
            batch: &batch,
            clear: (!backdrop).then_some([0.0, 0.0, 0.0, 1.0]),
            blend: BlendMode::Replace,
            block: "test present",
            scissor: None,
        },
    );
}

/// One present into a fresh 64x64 target, read back.
fn present(
    gpu: &Gpu,
    renderer: &mut Renderer,
    textures: &HashMap<TextureId, Texture>,
    picture: TextureId,
    ambilight: bool,
) -> Pixels {
    present_sized(
        gpu,
        renderer,
        textures,
        picture,
        (PICTURE_WIDTH, PICTURE_HEIGHT),
        (SIZE, SIZE),
        ambilight,
    )
}

/// One present of a `picture_size` picture into a fresh `window` target, read
/// back.
#[allow(clippy::too_many_arguments)]
fn present_sized(
    gpu: &Gpu,
    renderer: &mut Renderer,
    textures: &HashMap<TextureId, Texture>,
    picture: TextureId,
    picture_size: (u32, u32),
    window: (u32, u32),
    ambilight: bool,
) -> Pixels {
    let target = Target::new(gpu, window.0, window.1, FORMAT);
    compose_sized(
        gpu,
        renderer,
        &target.view,
        window,
        textures,
        picture,
        picture_size,
        ambilight,
    );
    Pixels {
        width: window.0,
        data: target.read_rgba(gpu),
    }
}

/// The game rectangle for a 32x16 picture in the 64x64 test window: full width,
/// 32 pixels tall, centred vertically. The bars are 0..16 and 48..64.
const GAME_TOP: u32 = 16;
const GAME_BOTTOM: u32 = 48;

fn assert_interior_identical(off: &Pixels, on: &Pixels, what: &str) {
    for y in GAME_TOP..GAME_BOTTOM {
        for x in 0..SIZE {
            assert_eq!(
                off.at(x, y),
                on.at(x, y),
                "{what}: the picture changed at ({x}, {y})"
            );
        }
    }
}

#[test]
fn ambilight_leaves_the_game_picture_pixel_identical_and_fills_only_the_bars() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let id = TextureId(1);
    canvas.texture(
        1,
        PICTURE_WIDTH,
        PICTURE_HEIGHT,
        &picture(0),
        Filter::Nearest,
    );

    let off = present(
        &canvas.gpu,
        &mut canvas.renderer,
        &canvas.textures,
        id,
        false,
    );
    let on = present(
        &canvas.gpu,
        &mut canvas.renderer,
        &canvas.textures,
        id,
        true,
    );

    // The feature is exactly a bars fill: every pixel of the game is what the
    // old path drew, and the bars are no longer the clear colour.
    assert_interior_identical(&off, &on, "ambilight on");
    // The light hugs the picture: the rows next to it are lit.
    for y in GAME_TOP - 6..GAME_TOP {
        let before = off.at(SIZE / 2, y);
        let after = on.at(SIZE / 2, y);
        assert_eq!(before, [0, 0, 0, 255], "the off path clears the bars black");
        assert_ne!(after, before, "the on path fills the top bar at y {y}");
        assert!(
            after.iter().take(3).any(|channel| *channel > 4),
            "the top bar is not black at y {y}: {after:?}"
        );
        assert!(
            after.iter().take(3).all(|channel| *channel <= 218),
            "the glow is the picture's average, never brighter: {after:?}"
        );
    }
    for y in GAME_BOTTOM..GAME_BOTTOM + 6 {
        assert_eq!(off.at(SIZE / 2, y), [0, 0, 0, 255]);
        assert_ne!(
            on.at(SIZE / 2, y),
            off.at(SIZE / 2, y),
            "the on path fills the bottom bar at y {y}"
        );
    }
    // And it is faded away at the window's own border, so the bars are not a
    // second picture but a light around this one.
    for y in [0, SIZE - 1] {
        assert_eq!(
            on.at(SIZE / 2, y),
            [0, 0, 0, 255],
            "the fade reaches black at the border, row {y}"
        );
    }
}

#[test]
fn a_new_frame_changes_the_bars_and_the_picture_together() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let first = TextureId(1);
    let second = TextureId(2);
    canvas.texture(
        first.0,
        PICTURE_WIDTH,
        PICTURE_HEIGHT,
        &picture(0),
        Filter::Nearest,
    );
    canvas.texture(
        second.0,
        PICTURE_WIDTH,
        PICTURE_HEIGHT,
        &picture(1),
        Filter::Nearest,
    );

    let first_on = present(
        &canvas.gpu,
        &mut canvas.renderer,
        &canvas.textures,
        first,
        true,
    );
    let second_on = present(
        &canvas.gpu,
        &mut canvas.renderer,
        &canvas.textures,
        second,
        true,
    );
    let second_off = present(
        &canvas.gpu,
        &mut canvas.renderer,
        &canvas.textures,
        second,
        false,
    );

    // The game made a new frame: its own pixels moved and so did the bars.
    assert_ne!(
        first_on.at(SIZE / 2, GAME_TOP + 4),
        second_on.at(SIZE / 2, GAME_TOP + 4),
        "the interior follows the new frame"
    );
    assert_ne!(
        first_on.at(SIZE / 2, 4),
        second_on.at(SIZE / 2, 4),
        "the backdrop follows the new frame"
    );
    // Being on never changes what the new frame looks like inside the game.
    assert_interior_identical(&second_off, &second_on, "ambilight on, second frame");
}

#[test]
fn a_window_without_bars_gets_no_backdrop_at_all() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let id = TextureId(1);
    canvas.texture(
        1,
        SIZE,
        SIZE,
        &solid(SIZE, SIZE, [20, 40, 80, 255]),
        Filter::Nearest,
    );
    let layout = Letterbox::fit([SIZE, SIZE], [SIZE, SIZE]);
    assert!(!layout.has_bars());

    let before = canvas.target.read_rgba(&canvas.gpu);
    canvas.renderer.draw_backdrop(
        &canvas.gpu,
        Backdrop {
            view: &canvas.target.view,
            format: FORMAT,
            size: (SIZE, SIZE),
            textures: &canvas.textures,
            picture: id,
            layout,
            clear: [1.0, 0.0, 1.0, 1.0],
            block: "test no bars",
        },
    );
    let after = canvas.target.read_rgba(&canvas.gpu);
    assert_eq!(
        before, after,
        "no bars means no pass, not even a clear of the wrong colour"
    );
}

/// The mean colour of one wide slice of a picture: the `zones` x `zones` grid
/// the ambilight pass reduces it to, in 0..=1.
fn zone_average(pixels: &[u8], width: u32, height: u32, column: u32, row: u32) -> [f32; 3] {
    let zones = ZONES;
    let (x0, x1) = (width * column / zones, width * (column + 1) / zones);
    let (y0, y1) = (height * row / zones, height * (row + 1) / zones);
    let mut sum = [0.0f64; 3];
    let mut count = 0.0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let at = ((y * width + x) * 4) as usize;
            for channel in 0..3 {
                sum[channel] += pixels[at + channel] as f64 / 255.0;
            }
            count += 1.0;
        }
    }
    let mean = sum.map(|channel| (channel / count) as f32);
    let luma = 0.299 * mean[0] + 0.587 * mean[1] + 0.114 * mean[2];
    mean.map(|channel| (luma + (channel - luma) * SATURATION).clamp(0.0, 1.0))
}

/// What the glow must be for a `zone` mean at `fade`, in 0..=1: the average,
/// dimmed by `GLOW` and the fade. The 8-bit target clamps.
fn expected_glow(zone: [f32; 3], fade: f32) -> [f32; 3] {
    zone.map(|channel| (channel * GLOW * fade).min(1.0))
}

/// The byte the target should hold for a 0..=1 colour.
fn bytes(colour: [f32; 3]) -> [i32; 3] {
    colour.map(|channel| (channel * 255.0).round() as i32)
}

/// The nearest window pixel a distance of one pixel outside the picture, on
/// each side, as (x, y) with the picture's `dst`.
fn against(dst: [f32; 4], side: usize) -> (u32, u32) {
    let (left, top) = (dst[0], dst[1]);
    let (right, bottom) = (left + dst[2], top + dst[3]);
    match side {
        0 => (left as u32 + 8, top as u32 - 1),
        1 => (left as u32 + 8, bottom as u32),
        2 => (left as u32 - 1, top as u32 + 8),
        _ => (right as u32, top as u32 + 8),
    }
}

#[test]
fn the_glow_is_one_wide_average_per_zone_of_the_edge_next_to_it() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let size = (320u32, 240u32);
    let pixels = edge_picture(size.0, size.1);
    let id = TextureId(1);
    canvas.texture(1, size.0, size.1, &pixels, Filter::Nearest);

    // A letterboxed window: the bars are above and below, so the glow must be
    // the picture's top row of zones above and its bottom row below.
    let window = (320u32, 300u32);
    let present = present_sized(
        &canvas.gpu,
        &mut canvas.renderer,
        &canvas.textures,
        id,
        size,
        window,
        true,
    );
    let layout = Letterbox::fit([size.0, size.1], [window.0, window.1]);
    assert!(layout.has_bars());
    // The nearest pixel of a bar is half a pixel outside the picture: its
    // centre is at `y + 0.5`, and the shader sees that centre.
    let light = fade(0.5, layout.dst[1]);
    for column in 0..ZONES {
        // The zone's own centre along the edge is where the interpolation
        // between zones has nothing to blend.
        let x = (layout.dst[0] + (column as f32 + 0.5) * layout.dst[2] / ZONES as f32) as u32;
        let want = bytes(expected_glow(
            zone_average(&pixels, size.0, size.1, column, 0),
            light,
        ));
        let (_, y) = against(layout.dst, 0);
        let got = present.at(x, y);
        for channel in 0..3 {
            assert!(
                (got[channel] as i32 - want[channel]).abs() <= 16,
                "the top bar at zone {column} is not that zone's average: want {want:?}, have {got:?} at ({x}, {y})"
            );
        }
        let want = bytes(expected_glow(
            zone_average(&pixels, size.0, size.1, column, ZONES - 1),
            fade(
                0.5,
                (window.1 as f32 - layout.dst[1] - layout.dst[3]).max(1.0),
            ),
        ));
        let (_, y) = against(layout.dst, 1);
        let got = present.at(x, y);
        for channel in 0..3 {
            assert!(
                (got[channel] as i32 - want[channel]).abs() <= 16,
                "the bottom bar at zone {column} is not that zone's average: want {want:?}, have {got:?} at ({x}, {y})"
            );
        }
    }

    // A pillarboxed window: the bars are left and right, so the glow must be
    // the picture's first and last column of zones.
    let window = (400u32, 240u32);
    let present = present_sized(
        &canvas.gpu,
        &mut canvas.renderer,
        &canvas.textures,
        id,
        size,
        window,
        true,
    );
    let layout = Letterbox::fit([size.0, size.1], [window.0, window.1]);
    assert!(layout.has_bars());
    let light = fade(0.5, layout.dst[0]);
    for row in 0..ZONES {
        let y = (layout.dst[1] + (row as f32 + 0.5) * layout.dst[3] / ZONES as f32) as u32;
        let (x, _) = against(layout.dst, 2);
        let want = bytes(expected_glow(
            zone_average(&pixels, size.0, size.1, 0, row),
            light,
        ));
        let got = present.at(x, y);
        for channel in 0..3 {
            assert!(
                (got[channel] as i32 - want[channel]).abs() <= 16,
                "the left bar at zone {row} is not that zone's average: want {want:?}, have {got:?} at ({x}, {y})"
            );
        }
        let (x, _) = against(layout.dst, 3);
        let want = bytes(expected_glow(
            zone_average(&pixels, size.0, size.1, ZONES - 1, row),
            fade(
                0.5,
                (window.0 as f32 - layout.dst[0] - layout.dst[2]).max(1.0),
            ),
        ));
        let got = present.at(x, y);
        for channel in 0..3 {
            assert!(
                (got[channel] as i32 - want[channel]).abs() <= 16,
                "the right bar at zone {row} is not that zone's average: want {want:?}, have {got:?} at ({x}, {y})"
            );
        }
    }
}

#[test]
fn the_glow_drops_the_detail_a_copy_of_the_frame_would_keep() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let size = (320u32, 240u32);
    let window = (320u32, 300u32);
    for (name, pixels) in [
        ("two-pixel checker", checker_picture(size.0, size.1)),
        ("white text strokes", text_picture(size.0, size.1)),
    ] {
        canvas.texture(1, size.0, size.1, &pixels, Filter::Nearest);
        let present = present_sized(
            &canvas.gpu,
            &mut canvas.renderer,
            &canvas.textures,
            TextureId(1),
            size,
            window,
            true,
        );
        let layout = Letterbox::fit([size.0, size.1], [window.0, window.1]);
        let (_, y) = against(layout.dst, 0);
        let light = fade(0.5, layout.dst[1]);
        // The picture's mean, straight off the CPU.
        let mean = (0..ZONES)
            .map(|column| zone_average(&pixels, size.0, size.1, column, 0))
            .fold([0.0f32; 3], |sum, zone| {
                [
                    sum[0] + zone[0] / ZONES as f32,
                    sum[1] + zone[1] / ZONES as f32,
                    sum[2] + zone[2] / ZONES as f32,
                ]
            });
        let want = bytes(expected_glow(mean, light));

        // Along the edge the bar must be smooth: a copy of the frame would
        // swing between black and white from pixel to pixel, and a two-pixel
        // checker would beat against the sampling grid. The only variation
        // allowed is the slow interpolation between the zones.
        let mut low = 255i32;
        let mut high = 0i32;
        let mut previous: Option<i32> = None;
        let mut biggest_step = 0i32;
        for x in 8..window.0 - 8 {
            let got = present.at(x, y);
            let luma = (got[0] as i32 + got[1] as i32 + got[2] as i32) / 3;
            low = low.min(luma);
            high = high.max(luma);
            if let Some(previous) = previous {
                biggest_step = biggest_step.max((luma - previous).abs());
            }
            previous = Some(luma);
            for channel in 0..3 {
                assert!(
                    (got[channel] as i32 - want[channel]).abs() <= 20,
                    "{name}: the bar is not the picture's average at ({x}, {y}): want {want:?}, have {got:?}"
                );
            }
        }
        assert!(
            biggest_step <= 2,
            "{name}: the bar has pixel detail along the edge, {biggest_step} levels between neighbours ({low}..{high})"
        );
        assert!(
            high - low <= 30,
            "{name}: the bar keeps the picture's structure along the edge ({low}..{high})"
        );
        assert!(
            high <= 150,
            "{name}: the bar is a glow, not a second picture ({high})"
        );
    }
}

#[test]
fn the_glow_fades_from_the_pictures_edge_to_the_window_border() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let size = (320u32, 240u32);
    let window = (320u32, 400u32);
    canvas.texture(
        1,
        size.0,
        size.1,
        &checker_picture(size.0, size.1),
        Filter::Nearest,
    );
    let present = present_sized(
        &canvas.gpu,
        &mut canvas.renderer,
        &canvas.textures,
        TextureId(1),
        size,
        window,
        true,
    );
    let layout = Letterbox::fit([size.0, size.1], [window.0, window.1]);
    let top = layout.dst[1] as u32;
    fn luma(pixel: [u8; 4]) -> i32 {
        (pixel[0] as i32 + pixel[1] as i32 + pixel[2] as i32) / 3
    }
    // The pixel next to the picture is the brightest, the window's own border
    // is black, and no row outward is brighter than the row inside it.
    let mut previous = luma(present.at(160, top - 1));
    assert!(previous > 40, "the glow must start bright: {previous}");
    for y in (0..top - 1).rev() {
        let here = luma(present.at(160, y));
        assert!(
            here <= previous,
            "row {y} ({here}) is brighter than the row inside it ({previous})"
        );
        previous = here;
    }
    assert_eq!(
        present.at(160, 0),
        [0, 0, 0, 255],
        "the fade ends in black at the window's border"
    );
}

#[test]
#[ignore = "prints a timing, not a gate; needs a GPU"]
fn the_ambilight_pass_costs_one_extra_full_window_draw() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let id = TextureId(1);
    canvas.texture(
        1,
        PICTURE_WIDTH,
        PICTURE_HEIGHT,
        &picture(0),
        Filter::Nearest,
    );
    // A full-HD window with a 2:1 picture: the game fills 1920x960 and the
    // backdrop pass covers 1920x1080. That is the real shape of the cost.
    let size = (1920u32, 1080u32);
    let target = Target::new(&canvas.gpu, size.0, size.1, FORMAT);

    let frames = 120u32;
    let mut time = |ambilight: bool| {
        // Warm up: pipeline creation is lazily paid once, not per frame.
        compose(
            &canvas.gpu,
            &mut canvas.renderer,
            &target.view,
            size,
            &canvas.textures,
            id,
            ambilight,
        );
        canvas
            .gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let started = std::time::Instant::now();
        for _ in 0..frames {
            compose(
                &canvas.gpu,
                &mut canvas.renderer,
                &target.view,
                size,
                &canvas.textures,
                id,
                ambilight,
            );
        }
        canvas
            .gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        started.elapsed() / frames
    };

    // Alternate the runs, so a clock or thermal drift does not decide.
    let mut off = std::time::Duration::ZERO;
    let mut on = std::time::Duration::ZERO;
    for _ in 0..3 {
        off += time(false);
        on += time(true);
    }
    let off = off / 3;
    let on = on / 3;
    eprintln!(
        "ambilight cost (1920x1080, {} frames, {}): off {:.3} ms/frame, on {:.3} ms/frame, +{:.3} ms",
        frames,
        canvas.gpu.info.summary(),
        off.as_secs_f64() * 1000.0,
        on.as_secs_f64() * 1000.0,
        (on.as_secs_f64() - off.as_secs_f64()) * 1000.0,
    );
}

/// Writes a pair of synthetic fixture frames for a visual check:
/// `/tmp/susanoo-ambilight/off.png`, `on.png` and `on-second-frame.png`.
/// The picture is synthetic, so this uses no game, no emulator and no phone.
#[test]
#[ignore = "writes fixture PNGs to /tmp; not a gate"]
fn ambilight_fixture_images() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let first = TextureId(1);
    let second = TextureId(2);
    canvas.texture(
        first.0,
        PICTURE_WIDTH,
        PICTURE_HEIGHT,
        &picture(0),
        Filter::Nearest,
    );
    canvas.texture(
        second.0,
        PICTURE_WIDTH,
        PICTURE_HEIGHT,
        &picture(1),
        Filter::Nearest,
    );
    let size = (480u32, 800u32);
    let target = Target::new(&canvas.gpu, size.0, size.1, FORMAT);
    let path = std::path::Path::new("/tmp/susanoo-ambilight");
    std::fs::create_dir_all(path).expect("fixture directory");

    let mut save = |name: &str, picture: TextureId, ambilight: bool| {
        compose(
            &canvas.gpu,
            &mut canvas.renderer,
            &target.view,
            size,
            &canvas.textures,
            picture,
            ambilight,
        );
        let pixels = target.read_rgba(&canvas.gpu);
        let image = image::RgbaImage::from_raw(size.0, size.1, pixels).expect("RGBA image");
        let file = path.join(name);
        image.save(&file).expect("PNG");
        eprintln!("wrote {}", file.display());
    };
    save("off.png", first, false);
    save("on.png", first, true);
    save("on-second-frame.png", second, true);
}

/* ---- edge-glow fixtures: what the bars must and must not show ---------- */

/// `width` x `height` RGBA, from a per-pixel function.
fn painted(width: u32, height: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            pixels.extend_from_slice(&paint(x, y));
        }
    }
    pixels
}

/// White two-pixel "text" strokes on near-black: the readable detail a bar fill
/// must lose, not copy.
fn text_picture(width: u32, height: u32) -> Vec<u8> {
    painted(width, height, |x, y| {
        if (y % 12) < 2 && (x % 7) < 4 {
            [255, 255, 255, 255]
        } else {
            [6, 8, 14, 255]
        }
    })
}

/// The highest frequency a picture can carry: a two-pixel black and white
/// checker, which a sparse point-sampling average would alias.
fn checker_picture(width: u32, height: u32) -> Vec<u8> {
    painted(width, height, |x, y| {
        if ((x / 2) + (y / 2)) % 2 == 0 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 255]
        }
    })
}

/// A different saturated colour hugging each of the four edges, so a glow that
/// took the wrong side would be obvious by eye and by pixel.
fn edge_picture(width: u32, height: u32) -> Vec<u8> {
    let (band_x, band_y) = ((width / 8).max(2), (height / 8).max(2));
    painted(width, height, |x, y| {
        if y < band_y {
            [235, 40, 40, 255] // top: red
        } else if y >= height - band_y {
            [40, 200, 70, 255] // bottom: green
        } else if x < band_x {
            [40, 70, 230, 255] // left: blue
        } else if x >= width - band_x {
            [230, 210, 40, 255] // right: yellow
        } else {
            [26, 26, 30, 255]
        }
    })
}

/// Writes the edge-glow fixtures for a visual check: the three worst-case
/// pictures, each in a letterboxed (480x800) and a pillarboxed (800x480)
/// window, into `/tmp/susanoo-ambilight-edge`. A game, an emulator and a phone
/// are not needed: the frames are synthetic and the target is offscreen.
#[test]
#[ignore = "writes fixture PNGs to /tmp; not a gate"]
fn ambilight_edge_glow_fixtures() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let size = (320u32, 240u32);
    let pictures: [(&str, Vec<u8>); 3] = [
        ("text", text_picture(size.0, size.1)),
        ("checker", checker_picture(size.0, size.1)),
        ("edges", edge_picture(size.0, size.1)),
    ];
    let paths = std::path::Path::new("/tmp/susanoo-ambilight-edge");
    std::fs::create_dir_all(paths).expect("fixture directory");

    let windows = [("letterbox", (480u32, 800u32)), ("pillarbox", (800, 480))];
    for (index, (name, pixels)) in pictures.iter().enumerate() {
        let id = TextureId(index as u32 + 1);
        canvas.texture(id.0, size.0, size.1, pixels, Filter::Nearest);
        for (layout, window) in windows {
            let target = Target::new(&canvas.gpu, window.0, window.1, FORMAT);
            for (tag, ambilight) in [("off", false), ("on", true)] {
                compose_sized(
                    &canvas.gpu,
                    &mut canvas.renderer,
                    &target.view,
                    window,
                    &canvas.textures,
                    id,
                    size,
                    ambilight,
                );
                let readback = target.read_rgba(&canvas.gpu);
                let image =
                    image::RgbaImage::from_raw(window.0, window.1, readback).expect("RGBA image");
                let file = paths.join(format!("{name}-{layout}-{tag}.png"));
                image.save(&file).expect("PNG");
                eprintln!("wrote {}", file.display());
            }
        }
    }
}

/// The edge glow over real game frames: every golden scene of the test game,
/// presented in a phone-shaped window (1080x2404, the pixel 10 Pro XL), so the
/// bars can be judged by eye and not only by an assertion. Writes
/// `/tmp/susanoo-ambilight-golden/<scene>.png`; the pictures are the golden
/// frames `tests/golden` already keeps, not a game and not a phone.
#[test]
#[ignore = "writes fixture PNGs to /tmp; not a gate"]
fn ambilight_golden_fixtures() {
    let Some(mut canvas) = Canvas::new() else {
        return;
    };
    let window = (1080u32, 2404u32);
    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden");
    let path = std::path::Path::new("/tmp/susanoo-ambilight-golden");
    std::fs::create_dir_all(path).expect("fixture directory");
    let target = Target::new(&canvas.gpu, window.0, window.1, FORMAT);
    for directory in ["xp", "vx"] {
        let entries = std::fs::read_dir(golden.join(directory)).expect("golden scenes");
        for entry in entries {
            let file = entry.expect("scene").path();
            if file.extension().and_then(|extension| extension.to_str()) != Some("png") {
                continue;
            }
            let image = image::open(&file).expect("golden PNG").to_rgba8();
            let size = image.dimensions();
            let id = TextureId(1);
            canvas.texture(id.0, size.0, size.1, image.as_raw(), Filter::Nearest);
            compose_sized(
                &canvas.gpu,
                &mut canvas.renderer,
                &target.view,
                window,
                &canvas.textures,
                id,
                size,
                true,
            );
            let readback = target.read_rgba(&canvas.gpu);
            let out = image::RgbaImage::from_raw(window.0, window.1, readback).expect("RGBA image");
            let name = format!(
                "{directory}-{}.png",
                file.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("scene")
            );
            let file = path.join(name);
            out.save(&file).expect("PNG");
            eprintln!("wrote {}", file.display());
        }
    }
}
