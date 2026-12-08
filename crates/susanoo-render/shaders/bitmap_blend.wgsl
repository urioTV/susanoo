// RPG Maker XP's `Bitmap#blt` and `#stretch_blt`: blending a source bitmap onto
// what the destination bitmap already holds.
//
// This cannot be a fixed blend state, because it reads the destination: how
// much of the source lands depends on the alpha already there, and the result
// replaces the destination's four channels rather than blending into them
// (mkxp-z's `bitmapBlit.frag`). A render pass cannot read the attachment it
// writes to, so the caller copies the destination rectangle into a scratch
// texture first and this shader loads it by pixel position.
//
// The draw is one quad over the destination rectangle, generated from
// `vertex_index`: there is no vertex buffer to fill, and the rasteriser hands
// every pixel centre its own uv.

struct Uniforms {
    // The destination rectangle in target pixels: x, y, width, height. A
    // negative width or height mirrors the blit, as RGSS does.
    dst: vec4<f32>,
    // The source rectangle in source texels: x, y, width, height.
    src: vec4<f32>,
    // The source texture's size in texels, to normalise `src`.
    src_size: vec2<f32>,
    // The target's size in pixels, to reach clip space.
    target_size: vec2<f32>,
    // Where the clamped copy of the destination starts in the target. The
    // scratch holds the rectangle from its own top-left, so a pixel's position
    // in the scratch is its position in the target minus this.
    box_origin: vec2<f32>,
    // The bitmap's opacity, 0..=1, multiplied into the source's alpha.
    opacity: f32,
    _pad: f32,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(1) @binding(0) var src_texture: texture_2d<f32>;
@group(1) @binding(1) var dst_texture: texture_2d<f32>;
@group(1) @binding(2) var blit_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let corner = corners[index];
    // A negative width or height walks the quad the other way round, which
    // mirrors the source with it.
    let pixel = uniforms.dst.xy + corner * uniforms.dst.zw;
    let texel = uniforms.src.xy + corner * uniforms.src.zw;

    var out: VsOut;
    // Pixels to clip space; y grows downwards, as RGSS counts.
    out.position = vec4<f32>(
        pixel.x / uniforms.target_size.x * 2.0 - 1.0,
        1.0 - pixel.y / uniforms.target_size.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = texel / uniforms.src_size;
    return out;
}

// mkxp-z's `bitmapBlit.frag`, step for step, so the two round alike.
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let src = textureSample(src_texture, blit_sampler, in.uv);
    // `position` is this pixel's centre in the target; the copy starts at the
    // rectangle's clamped origin, so the difference is the texel to load.
    let texel = vec2<u32>(in.position.xy - uniforms.box_origin);
    let dst = textureLoad(dst_texture, texel, 0);

    let co1 = src.a * uniforms.opacity;
    let co2 = dst.a * (1.0 - co1);
    let res_a = co1 + co2;
    // A transparent result keeps the source's colour: the division would be
    // 0/0 there, and the engine's shader branches on exactly that.
    let blended = (co1 * src.rgb + co2 * dst.rgb) / select(1.0, res_a, res_a > 0.0);
    return vec4<f32>(select(src.rgb, blended, res_a > 0.0), res_a);
}
