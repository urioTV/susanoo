//! The quad batch: the engine's primitives, gathered into one draw per blend
//! mode.
//!
//! A frame is a list of [`Quad`]s. They are uploaded as instance data and drawn
//! with the pipelines in [`crate::blend`], in the order the engine added them,
//! so blending order is the engine's z order.

use bytemuck::{Pod, Zeroable};

/// One textured, tinted quad, as the shader reads it.
///
/// This is the `Instance` struct of `shaders/quad.wgsl`; keep the two in step.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Quad {
    /// Destination rectangle in target pixels, `x y width height`. A negative
    /// width or height mirrors, as RGSS does with a negative zoom.
    pub dst: [f32; 4],
    /// Source rectangle in texels, `u0 v0 u1 v1`. RGSS counts in pixels, so
    /// this does too; the shader divides by `texture_size` to reach UV.
    pub src: [f32; 4],
    /// Multiplied into the sampled texel, alpha included.
    pub tint: [f32; 4],
    /// The sampled texture's size in texels.
    pub texture_size: [f32; 2],
    /// Rotation in radians.
    pub rotation: f32,
    /// The origin the rotation turns around, counted from the quad's top-left,
    /// in destination pixels.
    pub origin: [f32; 2],
    /// RGSS `Tone`, normalised: red, green, blue added (-1..=1), gray (0..=1)
    /// mixed towards the luma first. Zero leaves the texel alone.
    pub tone: [f32; 4],
    /// RGSS `Color` (or a flash), normalised: the colour is mixed in by its
    /// alpha, after the tint. Zero alpha leaves the texel alone.
    pub color: [f32; 4],
    /// The bush and inversion, as the engine's sprite shader has them:
    /// `slope, intercept, opacity, flags`. Below the line `uv.y = slope * uv.x +
    /// intercept` (or `uv.x = … uv.y` with [`BUSH_ALONG_X`]) alpha is
    /// multiplied by `opacity`. Flags: [`BUSH_ALONG_X`], [`BUSH_UNDER`],
    /// [`INVERT`]. [`NO_BUSH`] leaves the texel alone.
    pub bush: [f32; 4],
}

/// `Quad::bush` flag: the bush line is measured along x (`uv.x < …`), the
/// engine's `bushY == false`.
pub const BUSH_ALONG_X: f32 = 1.0;
/// `Quad::bush` flag: the engine's `bushUnder`.
pub const BUSH_UNDER: f32 = 2.0;
/// `Quad::bush` flag: invert the colour (`Sprite#invert`, an mkxp-z addition).
pub const INVERT: f32 = 4.0;
/// `Quad::bush` that changes nothing: opacity 1 keeps every texel.
pub const NO_BUSH: [f32; 4] = [0.0, 0.0, 1.0, 0.0];

/// Which texture a quad samples. The top bit asks for linear sampling of the
/// same texture ([`TextureId::smooth`]); textures are stored without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u32);

impl TextureId {
    const SMOOTH: u32 = 1 << 31;

    /// The same texture, sampled linearly (the engine's `TEX::setSmooth`).
    pub fn smooth(self) -> Self {
        Self(self.0 | Self::SMOOTH)
    }

    /// Whether this id asks for linear sampling.
    pub fn is_smooth(self) -> bool {
        self.0 & Self::SMOOTH != 0
    }

    /// The texture itself, whatever the sampling.
    pub fn base(self) -> Self {
        Self(self.0 & !Self::SMOOTH)
    }
}

impl Quad {
    /// A quad drawing `texture`'s `src` rectangle (in texels) at `dst`,
    /// untinted and unrotated — the common case (`Bitmap#blt`, a sprite at
    /// rest). `texture_size` is the whole texture's size, in texels.
    pub fn blit(_texture: TextureId, dst: [f32; 4], src: [f32; 4], texture_size: [f32; 2]) -> Self {
        Self {
            dst,
            src,
            tint: [1.0; 4],
            texture_size,
            rotation: 0.0,
            origin: [0.0, 0.0],
            tone: [0.0; 4],
            color: [0.0; 4],
            bush: NO_BUSH,
        }
    }

    /// The same quad sampling the whole texture.
    pub fn whole(_texture: TextureId, dst: [f32; 4], texture_size: [f32; 2]) -> Self {
        Self::blit(
            _texture,
            dst,
            [0.0, 0.0, texture_size[0], texture_size[1]],
            texture_size,
        )
    }

    /// The same quad tinted, as RGSS's `Color` and `opacity` do.
    pub fn with_tint(mut self, tint: [f32; 4]) -> Self {
        self.tint = tint;
        self
    }

    /// The same quad turned `radians` around `origin` (counted from its
    /// top-left corner), as `Sprite#angle` does.
    pub fn with_rotation(mut self, radians: f32, origin: [f32; 2]) -> Self {
        self.rotation = radians;
        self.origin = origin;
        self
    }

    /// The four corners of the quad in target pixels, after the transform.
    ///
    /// The shader computes the same thing; this is the CPU side of it, used by
    /// the tests and by the clipping the engine still does.
    pub fn corners(&self) -> [[f32; 2]; 4] {
        const C: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let (sin, cos) = self.rotation.sin_cos();
        C.map(|corner| {
            let local = [corner[0] * self.dst[2], corner[1] * self.dst[3]];
            let around = [local[0] - self.origin[0], local[1] - self.origin[1]];
            [
                self.dst[0] + self.origin[0] + around[0] * cos - around[1] * sin,
                self.dst[1] + self.origin[1] + around[0] * sin + around[1] * cos,
            ]
        })
    }

    /// The axis-aligned box the quad covers, for clipping and tests.
    pub fn bounds(&self) -> [f32; 4] {
        let corners = self.corners();
        let mut min = corners[0];
        let mut max = corners[0];
        for corner in &corners[1..] {
            min[0] = min[0].min(corner[0]);
            min[1] = min[1].min(corner[1]);
            max[0] = max[0].max(corner[0]);
            max[1] = max[1].max(corner[1]);
        }
        [min[0], min[1], max[0] - min[0], max[1] - min[1]]
    }
}

/// Quads waiting to be drawn, in the order the engine added them.
///
/// The order is the paint order and is never rearranged: a later quad covers an
/// earlier one, whatever their textures. The renderer merges *consecutive*
/// quads that share a texture into one draw, so a tilemap (hundreds of tiles of
/// one texture) still costs one draw, while two textures interleaved keep their
/// order.
#[derive(Default, Debug)]
pub struct QuadBatch {
    quads: Vec<(TextureId, Quad)>,
}

impl QuadBatch {
    /// An empty batch.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a quad.
    pub fn push(&mut self, texture: TextureId, quad: Quad) {
        self.quads.push((texture, quad));
    }

    /// How many quads are waiting.
    pub fn len(&self) -> usize {
        self.quads.len()
    }

    /// Whether nothing is waiting.
    pub fn is_empty(&self) -> bool {
        self.quads.is_empty()
    }

    /// Forgets everything (the start of a frame).
    pub fn clear(&mut self) {
        self.quads.clear();
    }

    /// The quads in paint order, with their textures.
    pub fn quads(&self) -> &[(TextureId, Quad)] {
        &self.quads
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(dst: [f32; 4]) -> Quad {
        Quad::blit(TextureId(0), dst, [0.0, 0.0, 16.0, 16.0], [16.0, 16.0])
    }

    #[test]
    fn an_untouched_quad_covers_its_rectangle() {
        let corners = quad([10.0, 20.0, 30.0, 40.0]).corners();
        assert_eq!(
            corners,
            [[10.0, 20.0], [40.0, 20.0], [40.0, 60.0], [10.0, 60.0]]
        );
        assert_eq!(
            quad([10.0, 20.0, 30.0, 40.0]).bounds(),
            [10.0, 20.0, 30.0, 40.0]
        );
    }

    #[test]
    fn a_negative_size_mirrors_in_place() {
        // RGSS's mirror: the quad occupies the same box, turned around.
        let corners = quad([10.0, 20.0, -30.0, 40.0]).corners();
        assert_eq!(
            corners,
            [[10.0, 20.0], [-20.0, 20.0], [-20.0, 60.0], [10.0, 60.0]]
        );
        assert_eq!(
            quad([10.0, 20.0, -30.0, 40.0]).bounds(),
            [-20.0, 20.0, 30.0, 40.0]
        );
    }

    #[test]
    fn a_quarter_turn_around_the_centre_swaps_the_axes() {
        let turned = quad([0.0, 0.0, 10.0, 10.0])
            .with_rotation(std::f32::consts::FRAC_PI_2, [5.0, 5.0])
            .corners();
        // (0,0) turns to (10,0), (10,0) to (10,10), and so on.
        let round = |v: f32| (v * 1000.0).round() / 1000.0;
        assert_eq!(
            turned.map(|c| [round(c[0]), round(c[1])]),
            [[10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]
        );
    }

    #[test]
    fn a_batch_keeps_the_order_the_engine_added_quads_in() {
        let mut batch = QuadBatch::new();
        batch.push(TextureId(2), quad([0.0, 0.0, 1.0, 1.0]));
        batch.push(TextureId(1), quad([0.0, 1.0, 1.0, 1.0]));
        batch.push(TextureId(2), quad([0.0, 2.0, 1.0, 1.0]));
        assert_eq!(batch.len(), 3);
        // Never reordered by texture: a later quad paints over an earlier one.
        assert_eq!(
            batch
                .quads()
                .iter()
                .map(|(t, q)| (t.0, q.dst[1]))
                .collect::<Vec<_>>(),
            vec![(2, 0.0), (1, 1.0), (2, 2.0)]
        );
        batch.clear();
        assert!(batch.is_empty());
    }

    #[test]
    fn the_instance_layout_matches_the_shader() {
        // dst, src and tint are four floats each, then the texture size (two
        // floats), rotation and the origin (two floats).
        assert_eq!(
            std::mem::size_of::<Quad>(),
            16 + 16 + 16 + 8 + 4 + 8 + 16 + 16 + 16
        );
    }
}
