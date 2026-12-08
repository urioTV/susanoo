// The edge glow's colours: the game picture reduced to a `zones` x `zones`
// grid of wide-area averages.
//
// This is the pass that makes the light unreadable. Every zone is one slice of
// the picture (a quarter of the width by a quarter of the height, at four
// zones per edge), and its value is the mean of a jittered grid of taps spread
// over the whole slice: letters, faces and sprite detail are gone, the scene's
// palette is not. The target is `zones` x `zones` pixels in all — sixteen
// fragments for four zones per edge — so the pass costs less than a single
// scanline of the window.
//
// Each tap is a bilinear read, which averages four texels by itself; the taps
// are offset by a per-zone hash so a pattern whose period matches the tap grid
// (a two-pixel checker is the worst case) cannot bias every zone the same way.

struct Uniforms {
    // The picture in texels; unused beyond documentation of what is sampled.
    picture: vec2<f32>,
    // How many zones per edge, as a float (`zones` x `zones`).
    zones: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var picture_sampler: sampler;

// Taps per axis, per zone. 64 bilinear reads cover a 256-texel footprint, which
// averages a full picture slice far beyond what the eye can resolve in a bar.
const TAPS: u32 = 8u;

struct VsOut {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    out.position = vec4<f32>(positions[index], 0.0, 1.0);
    return out;
}

// A stable per-zone offset in 0..1 on both axes. Integer overflow wraps, which
// is the point: it is a hash, not arithmetic.
fn zone_offset(zone: vec2<u32>) -> vec2<f32> {
    var h = zone.x * 1664525u + zone.y * 1013904223u;
    h = h ^ (h >> 13u);
    h = h * 2654435761u;
    let x = f32(h & 0xffffu) / 65535.0;
    let y = f32(h >> 16u) / 65535.0;
    return vec2<f32>(x, y);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let zone = vec2<u32>(floor(in.position.xy));
    let size = uniforms.zones;
    let first = vec2<f32>(zone) / size;
    let step = 1.0 / size / f32(TAPS);
    let offset = zone_offset(zone);

    var sum = vec3<f32>(0.0);
    for (var y = 0u; y < TAPS; y = y + 1u) {
        for (var x = 0u; x < TAPS; x = x + 1u) {
            let uv = first + (vec2<f32>(f32(x), f32(y)) + offset) * step;
            sum = sum + textureSample(picture, picture_sampler, uv).rgb;
        }
    }
    return vec4<f32>(sum / f32(TAPS * TAPS), 1.0);
}
