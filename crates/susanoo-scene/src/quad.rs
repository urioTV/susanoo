//! The quad the engine hands the renderer (`MkxpzRenderQuad`).

/// `MkxpzRenderQuad` from the old host ABI: one textured quad, with the RGSS
/// effects the shader applies and the clip the engine's scene sets.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RenderQuad {
    /// Destination x, y, width, height (negative extents mirror).
    pub dst: [f32; 4],
    /// Source rectangle in texels: x0, y0, x1, y1.
    pub src: [f32; 4],
    /// Multiplied into the texel, alpha included.
    pub tint: [f32; 4],
    /// Radians, clockwise on screen, around `origin`.
    pub rotation: f32,
    /// Counted from the quad's top-left, in destination pixels.
    pub origin: [f32; 2],
    /// Normalised tone: rgb added, w = gray.
    pub tone: [f32; 4],
    /// Normalised colour mixed in by its alpha.
    pub color: [f32; 4],
    /// Bush slope, intercept, opacity, flags (1 along x, 2 under, 4 invert,
    /// 8 linear sampling).
    pub bush: [f32; 4],
    /// Clip x, y, width, height; width < 0 means none.
    pub clip: [i32; 4],
    pub texture: i32,
    pub blend: i32,
    pub effects: u32,
}

/// The renderer's white texel: a flat colour when tinted
/// (`MKXPZ_RENDER_WHITE`).
pub const WHITE: i32 = 0;
/// The frame drawn so far, which a `SNAPSHOT` item copies
/// (`MKXPZ_RENDER_SNAPSHOT`).
pub const SNAPSHOT: i32 = -1;

/// `MKXPZ_RENDER_NORMAL` and the other blend modes.
pub mod blend {
    pub const KEEP_DEST_ALPHA: i32 = 0;
    pub const NORMAL: i32 = 1;
    pub const ADDITION: i32 = 2;
    pub const SUBSTRACTION: i32 = 3;
    /// Adds its tint to the destination (a tone's bright side).
    pub const TONE_ADD: i32 = 4;
    /// Subtracts its tint from the destination (a tone's dark side).
    pub const TONE_SUBTRACT: i32 = 5;
    pub const REPLACE: i32 = 6;
}

/// `MKXPZ_RENDER_FX_*`: effects the quad lacks.
pub mod fx {
    pub const PATTERN: u32 = 1 << 4;
    pub const SMOOTH: u32 = 1 << 7;
}

/// Bush flag: linear sampling of the texture.
pub const SMOOTH_FLAG: u32 = 8;

impl RenderQuad {
    /// An untinted quad of `texture` with no effects and no clip.
    pub fn plain(texture: i32, blend: i32) -> Self {
        Self {
            tint: [1.0; 4],
            bush: [0.0, 0.0, 1.0, 0.0],
            clip: [0, 0, -1, -1],
            texture,
            blend,
            ..Self::default()
        }
    }
}
