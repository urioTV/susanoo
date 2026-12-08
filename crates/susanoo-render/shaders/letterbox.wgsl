// The letterbox/pillarbox edge glow: a soft light in the game's own colours,
// living in the bars around the picture.
//
// The light is built from a handful of wide-area averages of the picture (the
// zone grid this pass samples) and never from the picture itself, so no
// readable copy of the frame can appear in the bars. The zones are
// interpolated along the edge and the result is faded out from the picture's
// edge towards the window's border.
//
// The game quad is drawn over this pass with `Replace`, so only the bars
// around it stay visible. One cheap fragment pass: a zone sample and some
// arithmetic, no readback, no extra texture of the window's size.

struct Uniforms {
    // Window size in pixels. (`target` is reserved in WGSL.)
    surface: vec2<f32>,
    // Padding to the first vector's alignment; unused.
    padding: vec2<f32>,
    // The game quad in window pixels: x, y, width, height.
    dst: vec4<f32>,
    // Brightness at the picture's edge, saturation about the zone's luma,
    // number of zones per edge (half of one is an edge zone's centre), and an
    // unused fourth lane.
    tune: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
// The picture reduced to `zones` x `zones` wide-area averages: row 0 is the top
// edge, the last row the bottom edge, column 0 the left edge, the last column
// the right edge. Its linear filtering is the interpolation along the edge.
@group(1) @binding(0) var zones: texture_2d<f32>;
@group(1) @binding(1) var zones_sampler: sampler;

struct VsOut {
    // Clip space for the rasteriser; in the fragment it is the window pixel.
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    // One oversized triangle covers the window with three vertices instead of
    // six, and has no vertex buffer or instance data at all.
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let corner = positions[index];
    var out: VsOut;
    out.position = vec4<f32>(corner, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let pixel = in.position.xy;
    let left = uniforms.dst.x;
    let top = uniforms.dst.y;
    let right = uniforms.dst.x + uniforms.dst.z;
    let bottom = uniforms.dst.y + uniforms.dst.w;
    // How far the pixel is outside the picture on each axis, and how thick the
    // bar on that side is. Both are zero inside the picture, whose own pixels
    // this pass draws and the game quad covers.
    var across = vec2<f32>(0.0);
    if (pixel.x < left) {
        across = vec2<f32>(left - pixel.x, left);
    } else if (pixel.x > right) {
        across = vec2<f32>(pixel.x - right, uniforms.surface.x - right);
    }
    var down = vec2<f32>(0.0);
    if (pixel.y < top) {
        down = vec2<f32>(top - pixel.y, top);
    } else if (pixel.y > bottom) {
        down = vec2<f32>(pixel.y - bottom, uniforms.surface.y - bottom);
    }

    // A picture that keeps its aspect has one pair of bars, so the axis the
    // pixel is further outside of is the one it belongs to.
    let zones_per_edge = uniforms.tune.z;
    let centre = 0.5 / zones_per_edge;
    var uv: vec2<f32>;
    var outside: vec2<f32>;
    if (across.x >= down.x) {
        // A side bar: the zones' first or last column, along the picture's
        // height.
        let along = clamp((pixel.y - top) / uniforms.dst.w, 0.0, 1.0);
        uv = vec2<f32>(select(1.0 - centre, centre, pixel.x < left), along);
        outside = across;
    } else {
        // A top or bottom bar: the zones' first or last row, along the
        // picture's width.
        let along = clamp((pixel.x - left) / uniforms.dst.z, 0.0, 1.0);
        uv = vec2<f32>(along, select(1.0 - centre, centre, pixel.y < top));
        outside = down;
    }

    // The light: the average of a whole slice of the picture, saturated a
    // little so wide averages do not read as grey, dimmed by GLOW and faded
    // from the picture's edge to nothing at the window's border.
    let t = clamp(outside.x / max(outside.y, 1.0), 0.0, 1.0);
    let falloff = (1.0 - t) * (1.0 - t);
    let average = textureSample(zones, zones_sampler, uv).rgb;
    let luma = dot(average, vec3<f32>(0.299, 0.587, 0.114));
    let glow = mix(vec3<f32>(luma), average, uniforms.tune.y) * uniforms.tune.x * falloff;

    // Opaque: the pass also clears the window, so the bars can never show a
    // stale frame.
    return vec4<f32>(glow, 1.0);
}
