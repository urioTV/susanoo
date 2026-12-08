//! RGSS `Viewport`: its rectangle, the geometry its scene follows, and the
//! clip and effects it gives its children (`Viewport::composite` before the
//! class became Rust's; the engine's plan draws it now, in
//! `binding/scene-ruby.cpp`'s nested composite).
//!
//! A viewport is a scene inside a scene: its children draw clipped to its
//! rectangle, and the pixels they left are then toned (an rgb shift, and a grey
//! that replaces them with a greyed copy of themselves), mixed with a colour
//! and flashed. The tree — the member list, the z order and the composition
//! plan — is [`crate::scene`]'s, and the record that owns a viewport's scene is
//! the host's (`crates/susanoo-app/src/scene_host.rs`); the engine keeps the
//! scissor push/pop around that nested composition, because that is the frame
//! it draws. What is here is the decision and the items:
//!
//! - **the objects it points at**: the rectangle, the colour and the tone
//!   ([`crate::refs`], the same addresses the Ruby objects own), so the
//!   `Viewport#rect` object a script mutates in place is what the geometry and
//!   the scissor are read from;
//! - **the geometry**: its rectangle is its scene record's rectangle. The C++
//!   `syncRect` compared the Ruby object with the scene's geometry before every
//!   draw and pushed the change through (`onRectChange` → `setGeometryRect` →
//!   `notifyGeometryChange`); [`Viewport::sync_rect`] is that decision, and the
//!   engine notifies the members when it says the rectangle changed;
//! - **its own frame**: [`Viewport::composition`] is the clip the engine
//!   pushes and the hiding flash's early return, and [`Viewport::describe`]
//!   decides the effect items and their order, and whether there are any at
//!   all — the rectangle has to have area, an effect has to be visible, and the
//!   rectangle has to meet the scene the viewport sits in (the `onScreen` test,
//!   which used to be recomputed on every rect and parent-geometry change).
//!
//! The flash's arithmetic is the C++'s, unchanged: `Flashable::flashColor()`
//! hands over the colour already normalised (`flash(color, duration)` takes a
//! `Color` and the engine stores channel / 255), and [`Viewport::describe`]
//! divides by 255 once more, exactly where the C++ of the effects' port did.
//! That makes a viewport's flash 255 times fainter than the same flash on a
//! sprite; it is kept here on purpose (a port does not change what a script
//! sees), and no golden covers it, so changing it needs its own step.

use crate::item::Item;
use crate::quad::{self, RenderQuad};
use crate::refs::{self, Refs};
use crate::scene::{self, Geometry};

/// The value of `Tone#gray` / 255 past which nothing is visible.
const FLASH_HIDES: f64 = 255.0;

/// What the host resolved of a viewport for one frame. The C++ used to gather
/// the same numbers into a `MkxpzViewportFrame` and hand them over; the host
/// reads them from the objects the viewport points at, so no frame struct
/// crosses the ABI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The viewport's rectangle in screen pixels (`Viewport#rect`): the box
    /// its children are clipped to.
    pub rect: [i32; 4],
    /// The geometry of the scene the viewport sits in (its `onGeometryChange`
    /// rectangle); the effects are drawn only where the two overlap.
    pub parent: [i32; 4],
    /// The screen's size in pixels (`Graphics#width`/`height`).
    pub screen: [i32; 2],
    /// The colour mixed in: 0..255, its alpha 0 meaning "no colour".
    pub color: [f64; 4],
    /// The tone: rgb -255..255, the fourth (grey) 0..255.
    pub tone: [f64; 4],
    /// The flash colour as `Flashable::flashColor()` hands it over: 0..1, its
    /// alpha 0 meaning "no flash" (see the module's note).
    pub flash: [f64; 4],
    /// The flash hides everything (`Flashable::emptyFlashFlag`).
    pub empty_flash: bool,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            rect: [0; 4],
            parent: [0; 4],
            screen: [0; 2],
            color: [0.0; 4],
            tone: [0.0; 4],
            flash: [0.0; 4],
            empty_flash: false,
        }
    }
}

/// The viewport: the objects it points at, the geometry of the scene it sits
/// in, and the items of its last frame.
///
/// Its own rectangle is not kept here: the scene record holds it (it is the
/// rectangle the members are laid out in), and this only applies a change to
/// it, so there is one owner of the geometry.
#[derive(Debug, Clone, Default)]
pub struct Viewport {
    refs: Refs,
    /// The geometry of the scene the viewport is in, from the engine's
    /// `onGeometryChange`.
    pub geometry: Geometry,
    items: Vec<Item>,
}

/// The viewport's own frame as the engine draws it: the clip its children are
/// drawn inside, and whether a hiding flash replaces the children altogether.
///
/// This is what `Viewport::composite` decided before it drew: the rectangle the
/// scissor is pushed for, and the `emptyFlash()` early return (upstream's flash
/// that hides everything). The effects themselves are [`Viewport::describe`]'s;
/// both read the same [`Frame`], so the clip and the effects cannot disagree
/// about which rectangle the frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Composition {
    /// The scissor box the children are drawn inside (`Viewport#rect`).
    pub clip: [i32; 4],
    /// A hiding flash: draw nothing, the children included.
    pub hides: bool,
}

impl Viewport {
    /// The clip and the early return of this frame.
    pub fn composition(&self, frame: &Frame) -> Composition {
        Composition {
            clip: frame.rect,
            hides: frame.empty_flash,
        }
    }

    /// The object `which` names — the rectangle, the colour, the tone — as the
    /// engine's address, or 0 for none.
    pub fn reference(&self, which: i32) -> usize {
        self.refs.get(which)
    }

    /// Names the object `which` is. A viewport's three references are plain
    /// assignments; the Ruby object that owns each of them keeps owning it.
    ///
    /// The slots a sprite uses — its bitmap, its pattern, its source
    /// rectangle — stay empty: no `Viewport#` property points at one, so the
    /// engine never hands one over.
    pub fn set_reference(&mut self, which: i32, handle: usize) {
        if matches!(which, refs::RECT | refs::COLOR | refs::TONE) {
            self.refs.set(which, handle);
        }
    }

    /// Applies the rectangle the viewport holds to the scene record `scene`
    /// when it differs from the record's own rectangle, answering true when it
    /// did.
    ///
    /// This is `ViewportPrivate::syncRect`: the `Viewport#rect` object a script
    /// changes (`Rect#set`, `viewport.rect.x = 5`) reaches the geometry the
    /// members are laid out in here, before anything of the viewport is drawn.
    /// The caller (`Viewport::composite`) notifies the members when this says
    /// the geometry moved, which is the C++'s `notifyGeometryChange`.
    pub fn sync_rect(&mut self, rect: [i32; 4], scene: &mut scene::Scene) -> bool {
        if rect == scene.geometry().rect {
            return false;
        }
        scene.set_rect(rect);
        true
    }

    /// The effect items for this frame — nothing, or the grey, the tone's add
    /// and subtract, the colour and the flash, in that order.
    ///
    /// `needsEffectRender`: the rectangle has to have area, an effect has to be
    /// visible and the viewport has to meet the scene it sits in. A hiding
    /// flash draws nothing at all (the C++ returned before the children too).
    pub fn describe(&mut self, frame: &Frame) -> &[Item] {
        self.items.clear();
        if frame.empty_flash {
            return &self.items;
        }

        let color = frame.color.map(|v| (v / 255.0) as f32);
        let tone = frame.tone.map(|v| (v / 255.0) as f32);
        let flash = frame.flash.map(|v| (v / 255.0) as f32);

        let rect = frame.rect[2] > 0 && frame.rect[3] > 0;
        let on_screen = scene::rects_intersect(frame.parent, frame.rect);
        let tone_rgb =
            frame.tone[0] as i32 != 0 || frame.tone[1] as i32 != 0 || frame.tone[2] as i32 != 0;
        let tone_gray = frame.tone[3] as i32 != 0;
        let effect = tone_rgb || tone_gray || frame.color[3] != 0.0 || frame.flash[3] > 0.0;
        if !(rect && effect && on_screen) {
            return &self.items;
        }

        if tone_gray {
            // The screen as it is, greyed: a snapshot of the frame so far,
            // then the same pixels back greyed by `gray` (0..1).
            self.items.push(Item::snapshot());
            let mut quad = screen_quad(quad::SNAPSHOT, quad::blend::REPLACE, frame.screen);
            quad.tone[3] = tone[3];
            self.items.push(Item::quad(quad));
        }
        if tone_rgb {
            let add = [tone[0].max(0.0), tone[1].max(0.0), tone[2].max(0.0), 1.0];
            let sub = [
                (-tone[0]).max(0.0),
                (-tone[1]).max(0.0),
                (-tone[2]).max(0.0),
                1.0,
            ];
            if add[0] != 0.0 || add[1] != 0.0 || add[2] != 0.0 {
                self.items
                    .push(Item::quad(flat(add, quad::blend::TONE_ADD, frame.screen)));
            }
            if sub[0] != 0.0 || sub[1] != 0.0 || sub[2] != 0.0 {
                self.items.push(Item::quad(flat(
                    sub,
                    quad::blend::TONE_SUBTRACT,
                    frame.screen,
                )));
            }
        }
        if frame.color[3] != 0.0 {
            self.items.push(Item::quad(flat(
                color,
                quad::blend::KEEP_DEST_ALPHA,
                frame.screen,
            )));
        }
        if frame.flash[3] > 0.0 {
            self.items.push(Item::quad(flat(
                flash,
                quad::blend::KEEP_DEST_ALPHA,
                frame.screen,
            )));
        }
        let _ = FLASH_HIDES;
        &self.items
    }
}

/// A quad over the whole screen sampling `texture` (the snapshot's texels are
/// the screen's pixels; the white texel is one pixel).
fn screen_quad(texture: i32, blend: i32, screen: [i32; 2]) -> RenderQuad {
    let mut quad = RenderQuad::plain(texture, blend);
    quad.dst = [0.0, 0.0, screen[0] as f32, screen[1] as f32];
    quad.src = if texture == quad::SNAPSHOT {
        [0.0, 0.0, screen[0] as f32, screen[1] as f32]
    } else {
        [0.0, 0.0, 1.0, 1.0]
    };
    quad.bush[2] = 1.0;
    quad
}

/// A flat colour over the screen (`HostRender::flat`).
fn flat(rgba: [f32; 4], blend: i32, screen: [i32; 2]) -> RenderQuad {
    let mut quad = screen_quad(quad::WHITE, blend, screen);
    quad.tint = rgba;
    quad
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame {
            rect: [10, 20, 100, 80],
            parent: [0, 0, 640, 480],
            screen: [640, 480],
            ..Frame::default()
        }
    }

    /// The scene record a viewport's geometry is applied to (the engine's
    /// `Scene`, whose rectangle its members are laid out in).
    fn scene() -> scene::Scene {
        scene::Scene::new(0)
    }

    #[test]
    fn a_plain_viewport_draws_nothing() {
        let mut viewport = Viewport::default();
        assert!(viewport.describe(&frame()).is_empty());
    }

    #[test]
    fn an_empty_rectangle_or_an_offscreen_viewport_draws_nothing() {
        let mut viewport = Viewport::default();
        let mut f = frame();
        f.color = [255.0, 0.0, 0.0, 128.0];
        f.rect[2] = 0;
        assert!(viewport.describe(&f).is_empty());
        // The viewport and the scene it sits in do not meet.
        let mut f = frame();
        f.color = [255.0, 0.0, 0.0, 128.0];
        f.parent = [400, 0, 100, 100];
        assert!(viewport.describe(&f).is_empty());
        // ...and they meet again when the parent moves over it.
        f.parent = [0, 0, 640, 480];
        assert_eq!(viewport.describe(&f).len(), 1);
    }

    #[test]
    fn a_hiding_flash_draws_nothing_at_all() {
        let mut viewport = Viewport::default();
        let mut f = frame();
        f.color = [255.0, 0.0, 0.0, 128.0];
        f.empty_flash = true;
        assert!(viewport.describe(&f).is_empty());
    }

    #[test]
    fn the_tone_is_a_snapshot_then_add_and_subtract() {
        let mut viewport = Viewport::default();
        let mut f = frame();
        f.tone = [51.0, -102.0, 0.0, 0.0];
        let items = viewport.describe(&f);
        assert_eq!(items.len(), 2);
        let add = items[0].quad;
        assert_eq!(add.blend, quad::blend::TONE_ADD);
        assert_eq!(add.texture, quad::WHITE);
        assert!((add.tint[0] - 0.2).abs() < 1e-6);
        assert_eq!(add.tint[1], 0.0);
        assert_eq!(add.dst, [0.0, 0.0, 640.0, 480.0]);
        let sub = items[1].quad;
        assert_eq!(sub.blend, quad::blend::TONE_SUBTRACT);
        assert_eq!(sub.tint[0], 0.0);
        assert!((sub.tint[1] - 0.4).abs() < 1e-6);

        // Grey replaces the pixels with a greyed snapshot of themselves.
        let mut f = frame();
        f.tone = [51.0, 0.0, 0.0, 255.0];
        let items = viewport.describe(&f);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].op, crate::item::SNAPSHOT);
        let gray = items[1].quad;
        assert_eq!(gray.texture, quad::SNAPSHOT);
        assert_eq!(gray.blend, quad::blend::REPLACE);
        assert_eq!(gray.tone[3], 1.0);
        assert_eq!(gray.src, [0.0, 0.0, 640.0, 480.0]);
    }

    #[test]
    fn colour_and_flash_keep_the_destination_alpha() {
        let mut viewport = Viewport::default();
        let mut f = frame();
        f.color = [0.0, 0.0, 255.0, 100.0];
        f.flash = [255.0, 255.0, 0.0, 200.0];
        let items = viewport.describe(&f);
        assert_eq!(items.len(), 2);
        for item in items {
            assert_eq!(item.quad.blend, quad::blend::KEEP_DEST_ALPHA);
            assert_eq!(item.quad.texture, quad::WHITE);
        }
        assert!((items[0].quad.tint[3] - 100.0 / 255.0).abs() < 1e-6);
        assert!((items[1].quad.tint[0] - 1.0).abs() < 1e-6);
    }

    /* ---- the rectangle and the geometry it feeds ----------------------- */

    #[test]
    fn a_rect_that_moved_is_the_scenes_and_is_reported_once() {
        let mut viewport = Viewport::default();
        let mut scene = scene();
        scene.set_rect([10, 20, 100, 80]);
        // The scene record already holds it: nothing changed, nothing to
        // notify (the first frame after a viewport was made).
        assert!(!viewport.sync_rect([10, 20, 100, 80], &mut scene));
        assert_eq!(scene.geometry().rect, [10, 20, 100, 80]);

        // A script moved the Rect object in place (`viewport.rect.set`).
        assert!(viewport.sync_rect([30, 40, 50, 60], &mut scene));
        assert_eq!(scene.geometry().rect, [30, 40, 50, 60]);
        // ...and the next frame sees no change again.
        assert!(!viewport.sync_rect([30, 40, 50, 60], &mut scene));
        // The origin is the scene's own business (`ox`/`oy`), not the rect's.
        scene.set_orig([7, 9]);
        assert!(viewport.sync_rect([0, 0, 1, 1], &mut scene));
        assert_eq!(scene.geometry().orig, [7, 9]);
    }

    #[test]
    fn the_objects_a_viewport_points_at_are_its_own() {
        let mut viewport = Viewport::default();
        for (slot, which) in [crate::refs::RECT, crate::refs::COLOR, crate::refs::TONE]
            .into_iter()
            .enumerate()
        {
            assert_eq!(viewport.reference(which), 0);
            viewport.set_reference(which, 0x2000 + slot);
            assert_eq!(viewport.reference(which), 0x2000 + slot);
        }
        // The slots a sprite uses are not a viewport's: a viewport has no
        // bitmap and no source rectangle of its own.
        assert_eq!(viewport.reference(crate::refs::BITMAP), 0);
        assert_eq!(viewport.reference(crate::refs::SRC_RECT), 0);
        viewport.set_reference(crate::refs::BITMAP, 0x3000);
        assert_eq!(viewport.reference(crate::refs::BITMAP), 0);
        // Clearing a reference is an assignment like any other.
        viewport.set_reference(crate::refs::RECT, 0);
        assert_eq!(viewport.reference(crate::refs::RECT), 0);
    }
}
