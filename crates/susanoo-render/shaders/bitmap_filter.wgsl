// RPG Maker XP's whole-bitmap filters: `Bitmap#hue_change` and `Bitmap#blur`,
// step for step what mkxp-z's `shader/hue.frag` and `shader/blur.frag` do, so
// the two round alike.
//
// Both filters rewrite the bitmap from its own pixels, and a render pass cannot
// read the attachment it writes to, so the caller renders into a scratch
// texture of the same size and copies the result back. Every read here is a
// `textureLoad` at an integer pixel — nearest, at the pixel centre, which is
// what the engine's sampler does — with the coordinates clamped to the edge
// (the GPU sampler's clamp-to-edge).
//
// One module, four entry points: the full-screen triangle, the hue pass and
// the two blur passes. The blur is two draws, horizontal then vertical, because
// each one only reads its own row or column.

struct Uniforms {
    // The hue turn as a fraction of a full turn, already wrapped to 0..1 by the
    // caller. The blur passes ignore it.
    hue_adjust: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(1) @binding(0) var source_texture: texture_2d<f32>;

// A full-screen triangle from `vertex_index`: no vertex buffer to fill, and the
// rasteriser hands every pixel centre its own position, which is all the
// filters need.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );

    var out: VsOut;
    out.position = vec4<f32>(corners[index], 0.0, 1.0);
    return out;
}

// The integer texel this fragment covers: `position` is the pixel's centre, so
// flooring it gives the pixel the texel belongs to.
fn texel_at(position: vec2<f32>) -> vec2<i32> {
    return vec2<i32>(floor(position));
}

// The source texel at `texel`, clamped to the edge of the image — the
// clamp-to-edge the engine's sampler would do.
fn load_source(texel: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(source_texture));
    let clamped = clamp(texel, vec2<i32>(0, 0), size - vec2<i32>(1, 1));
    return textureLoad(source_texture, clamped, 0);
}

// mkxp-z's `hue.frag`, the standard rgb/hsv pair included: the same steps in
// the same order leave the same rounding.
fn rgb2hsv(c: vec3<f32>) -> vec3<f32> {
    let K = vec4<f32>(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    let p = mix(vec4<f32>(c.bg, K.wz), vec4<f32>(c.gb, K.xy), step(c.b, c.g));
    let q = mix(vec4<f32>(p.xyw, c.r), vec4<f32>(c.r, p.yzx), step(p.x, c.r));
    let d = q.x - min(q.w, q.y);
    let eps = 1.0e-10;
    return vec3<f32>(abs(q.z + (q.w - q.y) / (6.0 * d + eps)), d / (q.x + eps), q.x);
}

fn hsv2rgb(c: vec3<f32>) -> vec3<f32> {
    let K = vec4<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
    let p = abs(fract(c.xxx + K.xyz) * 6.0 - K.www);
    return c.z * mix(K.xxx, clamp(p - K.xxx, vec3<f32>(0.0), vec3<f32>(1.0)), c.y);
}

// `Bitmap#hue_change`: turn the hue, keep the alpha. A grey has no hue to turn,
// so it comes back unchanged.
@fragment
fn fs_hue(in: VsOut) -> @location(0) vec4<f32> {
    let color = load_source(texel_at(in.position.xy));
    var hsv = rgb2hsv(color.rgb);
    hsv.x += uniforms.hue_adjust;
    return vec4<f32>(hsv2rgb(hsv), color.a);
}

// One pass of `Bitmap#blur`: a three-tap box over the pixel and its two
// horizontal neighbours, all four channels averaged.
@fragment
fn fs_blur_horizontal(in: VsOut) -> @location(0) vec4<f32> {
    let texel = texel_at(in.position.xy);
    let left = load_source(texel + vec2<i32>(-1, 0));
    let centre = load_source(texel);
    let right = load_source(texel + vec2<i32>(1, 0));
    return (left + centre + right) / 3.0;
}

// The other pass: the same three taps down the column, reading what the
// horizontal pass left behind.
@fragment
fn fs_blur_vertical(in: VsOut) -> @location(0) vec4<f32> {
    let texel = texel_at(in.position.xy);
    let above = load_source(texel + vec2<i32>(0, -1));
    let centre = load_source(texel);
    let below = load_source(texel + vec2<i32>(0, 1));
    return (above + centre + below) / 3.0;
}
