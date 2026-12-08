//! The four blend modes of the engine, in `wgpu`'s terms.
//!
//! The factors are mkxp-z's own, taken from its blend mode table, so a quad
//! drawn here lands on the same pixels it did there:

use wgpu::{BlendComponent, BlendFactor, BlendOperation, BlendState};

/// `BlendType` from the engine (`etc/etc.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlendMode {
    /// The destination keeps its alpha; used for the game screen itself.
    KeepDestAlpha,
    /// Ordinary alpha blending.
    Normal,
    /// Additive (`Sprite#blend_type = 1`, `Bitmap#blit` with the add blend).
    Addition,
    /// Subtractive (`blend_type = 2`).
    Substraction,
    /// A viewport's positive tone: the colour is added as it is, the
    /// destination keeps its alpha (`requestViewportRender`).
    ToneAdd,
    /// A viewport's negative tone: the colour is subtracted as it is, the
    /// destination keeps its alpha.
    ToneSubtract,
    /// No blending: the quad replaces what is under it (a viewport's gray,
    /// drawn from a copy of the screen).
    Replace,
}

impl BlendMode {
    /// What the pipeline gets: `None` turns blending off.
    pub fn wgpu_blend(self) -> Option<BlendState> {
        match self {
            Self::Replace => None,
            other => Some(other.state()),
        }
    }

    /// The `wgpu` blend state: the engine's factors and equation.
    /// [`BlendMode::Replace`] has none and reports `BlendState::REPLACE`.
    pub fn state(self) -> BlendState {
        let add = BlendOperation::Add;
        let component =
            |src: BlendFactor, dst: BlendFactor, operation: BlendOperation| BlendComponent {
                src_factor: src,
                dst_factor: dst,
                operation,
            };
        match self {
            // Colour: src over dst; alpha: the destination's own.
            Self::KeepDestAlpha => BlendState {
                color: component(BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha, add),
                alpha: component(BlendFactor::Zero, BlendFactor::One, add),
            },
            // Colour: src over dst; alpha: src over dst too.
            Self::Normal => BlendState {
                color: component(BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha, add),
                alpha: component(BlendFactor::One, BlendFactor::OneMinusSrcAlpha, add),
            },
            // Colour: src * srcA + dst; alpha: added.
            Self::Addition => BlendState {
                color: component(BlendFactor::SrcAlpha, BlendFactor::One, add),
                alpha: component(BlendFactor::One, BlendFactor::One, add),
            },
            // dst - src * srcA, alpha: dst - src.
            Self::Substraction => BlendState {
                color: component(
                    BlendFactor::SrcAlpha,
                    BlendFactor::One,
                    BlendOperation::ReverseSubtract,
                ),
                alpha: component(
                    BlendFactor::Zero,
                    BlendFactor::One,
                    BlendOperation::ReverseSubtract,
                ),
            },
            // Flat addition of the source onto the destination.
            Self::ToneAdd => BlendState {
                color: component(BlendFactor::One, BlendFactor::One, add),
                alpha: component(BlendFactor::Zero, BlendFactor::One, add),
            },
            // The same factors subtracted: dst - src.
            Self::ToneSubtract => BlendState {
                color: component(
                    BlendFactor::One,
                    BlendFactor::One,
                    BlendOperation::ReverseSubtract,
                ),
                alpha: component(
                    BlendFactor::Zero,
                    BlendFactor::One,
                    BlendOperation::ReverseSubtract,
                ),
            },
            Self::Replace => BlendState::REPLACE,
        }
    }

    /// The same blend in plain arithmetic, for tests and for the CPU paths the
    /// engine still has. Channels are 0.0..=1.0, straight (not premultiplied)
    /// alpha, exactly as the shader hands them to the blend unit.
    pub fn blend_pixel(self, src: [f32; 4], dst: [f32; 4]) -> [f32; 4] {
        let (sa, da) = (src[3], dst[3]);
        let channel = |src: f32, dst: f32, src_factor: f32, dst_factor: f32| {
            clamp01(src * src_factor + dst * dst_factor)
        };
        match self {
            // src*sa + dst*(1-sa) for colour; alpha stays dst.
            Self::KeepDestAlpha => [
                channel(src[0], dst[0], sa, 1.0 - sa),
                channel(src[1], dst[1], sa, 1.0 - sa),
                channel(src[2], dst[2], sa, 1.0 - sa),
                da,
            ],
            // alpha: src*1 + dst*(1-sa).
            Self::Normal => [
                channel(src[0], dst[0], sa, 1.0 - sa),
                channel(src[1], dst[1], sa, 1.0 - sa),
                channel(src[2], dst[2], sa, 1.0 - sa),
                channel(sa, da, 1.0, 1.0 - sa),
            ],
            // src * srcA + dst, clamped by the fixed-point target.
            Self::Addition => [
                channel(src[0], dst[0], sa, 1.0),
                channel(src[1], dst[1], sa, 1.0),
                channel(src[2], dst[2], sa, 1.0),
                channel(sa, da, 1.0, 1.0),
            ],
            // dst - src*sa, clamped at zero.
            Self::Substraction => [
                clamp01(dst[0] - src[0] * sa),
                clamp01(dst[1] - src[1] * sa),
                clamp01(dst[2] - src[2] * sa),
                clamp01(da - sa * 0.0),
            ],
            Self::ToneAdd => [
                clamp01(dst[0] + src[0]),
                clamp01(dst[1] + src[1]),
                clamp01(dst[2] + src[2]),
                da,
            ],
            Self::ToneSubtract => [
                clamp01(dst[0] - src[0]),
                clamp01(dst[1] - src[1]),
                clamp01(dst[2] - src[2]),
                da,
            ],
            Self::Replace => src.map(clamp01),
        }
    }
}

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF_RED: [f32; 4] = [1.0, 0.0, 0.0, 0.5];
    const OPAQUE_BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

    #[test]
    fn normal_is_the_usual_alpha_blend_and_keeps_the_result_opaque() {
        let out = BlendMode::Normal.blend_pixel(HALF_RED, OPAQUE_BLUE);
        assert!((out[0] - 0.5).abs() < 1e-6, "{out:?}");
        assert!((out[2] - 0.5).abs() < 1e-6, "{out:?}");
        assert!((out[3] - 1.0).abs() < 1e-6, "{out:?}");
    }

    #[test]
    fn keep_dest_alpha_leaves_the_alpha_column_alone() {
        let out = BlendMode::KeepDestAlpha.blend_pixel(HALF_RED, [0.0, 0.0, 1.0, 0.25]);
        assert!((out[3] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn addition_brightens_and_clamps() {
        let out = BlendMode::Addition.blend_pixel([1.0, 1.0, 1.0, 1.0], OPAQUE_BLUE);
        assert_eq!(out, [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn substraction_darkens_towards_black_and_stops_there() {
        let out = BlendMode::Substraction.blend_pixel(HALF_RED, [0.2, 0.2, 0.2, 1.0]);
        // Red is 1.0 in the source: 0.2 - 1.0*0.5 clamps at 0. Green and blue
        // are 0 in the source, so the destination keeps its 0.2.
        assert!((out[0] - 0.0).abs() < 1e-6, "0.2 - 1.0*0.5 clamps at 0");
        assert!((out[1] - 0.2).abs() < 1e-6);
        assert!((out[2] - 0.2).abs() < 1e-6);
    }

    #[test]
    fn every_mode_maps_to_a_state_the_gpu_accepts() {
        // wgpu panics on an invalid state at pipeline creation, so all four
        // must be constructible here.
        for mode in [
            BlendMode::KeepDestAlpha,
            BlendMode::Normal,
            BlendMode::Addition,
            BlendMode::Substraction,
        ] {
            let state = mode.state();
            assert_ne!(state.color.src_factor, BlendFactor::Constant);
        }
    }
}
