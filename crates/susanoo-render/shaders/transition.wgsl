// The engine's `Graphics.transition`: two frames cross-fading, with or without
// a transition map. Step for step what mkxp-z's `transSimple.frag` and
// `trans.frag` do, so the two round alike.
//
// All three textures are sampled at the same normalised uv — the pixel's
// centre over the target's size — so a map of any size is stretched over the
// whole screen, whatever its own size.

struct Uniforms {
    // How far the transition has gone: 0 shows the frozen scene, 1 the current
    // one.
    progress: f32,
    // How long one pixel's fade lasts, in the map's own units.
    vague: f32,
    // 1 while a transition map is bound, 0 for the plain fade. All three
    // textures are bound either way, so this is what picks the behaviour.
    has_map: f32,
    _pad: f32,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(1) @binding(0) var frozen_scene: texture_2d<f32>;
@group(1) @binding(1) var current_scene: texture_2d<f32>;
@group(1) @binding(2) var trans_map: texture_2d<f32>;
@group(1) @binding(3) var trans_sampler: sampler;

// A full-screen triangle from `vertex_index`: no vertex buffer to fill, and
// the rasteriser hands every pixel centre its own uv, which is exactly the
// (`pixel` + 0.5) / size the engine samples at.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    // Clip space is y up and the engine counts y down, hence the flipped v.
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let clip = corners[index];

    var out: VsOut;
    out.position = vec4<f32>(clip, 0.0, 1.0);
    out.uv = vec2<f32>(clip.x * 0.5 + 0.5, 0.5 - clip.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let old_frag = textureSample(frozen_scene, trans_sampler, in.uv);
    let new_frag = textureSample(current_scene, trans_sampler, in.uv);

    if (uniforms.has_map < 0.5) {
        // transSimple.frag: the whole screen fades together.
        return mix(old_frag, new_frag, uniforms.progress);
    }

    // trans.frag: the map's red says when a pixel starts, and `vague` how long
    // it then takes. A vague of 0 would divide zero by zero, so such a pixel is
    // left at its clamp — the transition simply never fades that pixel.
    let trans_v = textureSample(trans_map, trans_sampler, in.uv).r;
    let c_trans_v = clamp(trans_v, uniforms.progress, uniforms.progress + uniforms.vague);
    let fade = (c_trans_v - uniforms.progress) / uniforms.vague;
    let alpha = select(0.0, fade, uniforms.vague > 0.0);
    return mix(new_frag, old_frag, alpha);
}
