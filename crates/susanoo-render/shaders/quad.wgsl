// One RGSS drawing primitive: a textured quad, transformed and tinted.
//
// Everything the engine draws is one of these — a sprite, a bitmap blit, a
// window part, a tilemap tile, a plane. Which of them is composed into a frame
// is the engine's business; drawing it is this shader's.

// One instance per quad, read from a vertex buffer that steps per instance
// (`wgpu::VertexStepMode::Instance`). The `@location`s match the attribute
// order in the pipeline's vertex buffer layout.
struct Instance {
    // Destination quad in target pixels: x, y, width, height. A negative
    // width or height mirrors the quad, as RGSS does.
    @location(0) dst: vec4<f32>,
    // Source rectangle in texels: u0, v0, u1, v1.
    @location(1) src: vec4<f32>,
    // Tint multiplied into the texture, alpha included (RGSS Color, opacity).
    @location(2) tint: vec4<f32>,
    // The texture's size in texels: `src` is in texels too (RGSS counts in
    // pixels), so the shader divides by this to get normalised UV.
    @location(3) texture_size: vec2<f32>,
    // Rotation in radians.
    @location(4) rotation: f32,
    // The origin the rotation turns around, counted from the quad's top-left
    // corner, in destination pixels.
    @location(5) origin: vec2<f32>,
    // RGSS Tone, normalised: rgb added, w = gray.
    @location(6) tone: vec4<f32>,
    // RGSS Color or flash: mixed in by its alpha.
    @location(7) color: vec4<f32>,
    // slope, intercept, opacity, flags (1 = along x, 2 = under, 4 = invert).
    @location(8) bush: vec4<f32>,
};

struct Uniforms {
    // Target size in pixels, to reach clip space. (`target` is a reserved
    // word in WGSL, hence the name.)
    surface: vec2<f32>,
    _pad: vec2<f32>,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
    @location(2) tone: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) bush: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(1) @binding(0) var texture: texture_2d<f32>;
@group(1) @binding(1) var texture_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) index: u32, instance: Instance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let corner = corners[index];
    let local = vec2<f32>(corner.x * instance.dst.z, corner.y * instance.dst.w);
    let around = local - instance.origin;
    let c = cos(instance.rotation);
    let s = sin(instance.rotation);
    let turned = vec2<f32>(around.x * c - around.y * s, around.x * s + around.y * c);
    let pixel = instance.dst.xy + instance.origin + turned;

    var out: VsOut;
    // Pixels to clip space; y grows downwards, as RGSS counts.
    out.position = vec4<f32>(
        pixel.x / uniforms.surface.x * 2.0 - 1.0,
        1.0 - pixel.y / uniforms.surface.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = mix(instance.src.xy, instance.src.zw, corner) / instance.texture_size;
    out.tint = instance.tint;
    out.tone = instance.tone;
    out.color = instance.color;
    out.bush = instance.bush;
    return out;
}

// The engine's sprite shader (mkxp-z shader/sprite.frag), step for step, so
// the two round alike: gray, tone, opacity, colour, inversion, bush.
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var frag = textureSample(texture, texture_sampler, in.uv);

    let luma = dot(frag.rgb, vec3<f32>(0.299, 0.587, 0.114));
    var rgb = mix(frag.rgb, vec3<f32>(luma), in.tone.w) + in.tone.rgb;
    frag = vec4<f32>(rgb, frag.a) * in.tint;
    rgb = mix(frag.rgb, in.color.rgb, in.color.a);

    let flags = u32(in.bush.w);
    if (flags & 4u) != 0u {
        rgb = vec3<f32>(1.0) - rgb;
    }

    let along_x = (flags & 1u) != 0u;
    let under = (flags & 2u) != 0u;
    let across = select(in.uv.y, in.uv.x, along_x);
    let along = select(in.uv.x, in.uv.y, along_x);
    let below = across < in.bush.x * along + in.bush.y;
    let keep = select(0.0, 1.0, below == under);
    let alpha = frag.a * clamp(in.bush.z + keep, 0.0, 1.0);

    return vec4<f32>(rgb, alpha);
}
