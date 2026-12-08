//! What a scene object hands the renderer: quads, and offscreen targets
//! around some of them (`MkxpzSceneItem`).

use crate::quad::RenderQuad;

/// Draw `quad`.
pub const QUAD: i32 = 0;
/// Following quads go into texture `target[0]` of `target[1]` x `target[2]`,
/// cleared first.
pub const BEGIN_TARGET: i32 = 1;
/// Back to the screen.
pub const END_TARGET: i32 = 2;
/// Copies the frame drawn so far into `quad::SNAPSHOT`, in order with the
/// quads around it.
pub const SNAPSHOT: i32 = 3;

/// `MkxpzSceneItem`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Item {
    pub op: i32,
    pub target: [i32; 3],
    pub quad: RenderQuad,
}

impl Item {
    pub fn quad(quad: RenderQuad) -> Self {
        Self {
            op: QUAD,
            target: [0; 3],
            quad,
        }
    }

    pub fn begin_target(id: i32, width: i32, height: i32) -> Self {
        Self {
            op: BEGIN_TARGET,
            target: [id, width, height],
            quad: RenderQuad::default(),
        }
    }

    pub fn snapshot() -> Self {
        Self {
            op: SNAPSHOT,
            ..Self::default()
        }
    }

    pub fn end_target() -> Self {
        Self {
            op: END_TARGET,
            ..Self::default()
        }
    }
}
