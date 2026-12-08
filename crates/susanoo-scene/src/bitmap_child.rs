//! RGSS bitmap child ("mega bitmap paging"): mkxp-z's `Bitmap::spawnChild`,
//! `Bitmap::childUpdate` and `ChildPrivate` (`display/bitmap.cpp`), as pure
//! arithmetic. Nothing here calls C++, touches a texture or reads the engine:
//! the lead passes values in and applies what comes out.
//!
//! * [`plan_spawn`]: `spawnChild`'s sizes, from the parent's size, the host's
//!   max texture size and the graphics size. Pure; no bitmap is allocated.
//! * [`Child::new`]: the `ChildPrivate` constructor. The private state
//!   (`parentPos`, `dirty`, `oldVR`, `maxShrink`, ...) is kept in [`Child`].
//! * [`Child::update`]: `childUpdate`. Every `ChildPublic` input travels in as
//!   a [`Frame`]; the values `childUpdate` writes (`offset`, `zoom`,
//!   `srcRect`, `isVisible`) come back in an [`Output`]. When the child texture
//!   has to be rebuilt, [`Update::rebuild`] is set: the lead clears the child,
//!   then runs [`Update::copies`] in order, each one `stretchBlt(dst, parent,
//!   src, opacity)` of the C++.
//!
//! Numeric conventions follow the C++ exactly: `float` where the C++ uses
//! `float` (`Vec2`), `int` where it uses `int`, C `round` (half away from
//! zero), `floor`, `ceil`, float-to-int truncation, `std::min`/`std::max`
//! argument order, and the `clamp` template's check order.
//!
//! Two C++ quirks are kept on purpose and marked where they occur: the
//! `realZoom.x` used for the child's height in the rotated-visibility check,
//! and the lores size of hires children, which can exceed the max texture size.

use std::f64::consts::PI;

/// `Vec2i`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Vec2i {
    pub x: i32,
    pub y: i32,
}

impl Vec2i {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// `Vec2`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// `IntRect`: four `i32`s, in the layout the engine's `Rect` has.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IntRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    fn pos(self) -> Vec2i {
        Vec2i::new(self.x, self.y)
    }

    /// `IntRect::encloses`: `self` contains `o` (edges may touch).
    fn encloses(self, o: IntRect) -> bool {
        self.x <= o.x
            && self.y <= o.y
            && self.x + self.w >= o.x + o.w
            && self.y + self.h >= o.y + o.h
    }
}

/// `FloatRect`, as `rotate_rect` returns it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct FloatRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// `ChildPublic`, as it stands before one `childUpdate`, plus the graphics
/// size that `childUpdate` reads for its viewport (`shState->graphics()`).
///
/// `sceneRect` and `sceneOrig` are pointers in C++; here each is a value with
/// a presence flag (`has_*`, 0 or 1). A missing one means "no viewport": the
/// child is hidden, the way the engine's rect intersection fails on a null rect.
///
/// The output fields (`offset`, `zoom`, `src_rect`, `is_visible`) are the
/// values the previous update published. `childUpdate` leaves them alone in
/// some paths, so the lead passes back what it last wrote.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// `realOffset`.
    pub real_offset: Vec2i,
    /// `realZoom`. `x == -1.0` marks a Window; a zero component hides the child.
    pub real_zoom: Vec2,
    /// `offset` (previous published value).
    pub offset: Vec2,
    /// `zoom` (previous published value).
    pub zoom: Vec2,
    /// `width`, `height`: the window's size (`shared.width`, not the bitmap's).
    pub width: i32,
    pub height: i32,
    /// `realSrcRect`.
    pub real_src_rect: IntRect,
    /// `srcRect` (previous published value).
    pub src_rect: IntRect,
    /// `sceneRect` (the viewport) and whether it is set.
    pub scene_rect: IntRect,
    pub has_scene_rect: i32,
    /// `sceneOrig` and whether it is set.
    pub scene_orig: Vec2i,
    pub has_scene_orig: i32,
    /// `x`, `y`: the sprite's or window's position.
    pub x: i32,
    pub y: i32,
    /// `wrap`: the child is a Plane. Nonzero means wrap.
    pub wrap: i32,
    /// `mirrored`: used by Sprites.
    pub mirrored: i32,
    /// `angle` in degrees, used by Sprites and Planes.
    pub angle: f32,
    /// `waveAmp`.
    pub wave_amp: i32,
    /// `isVisible` (previous published value; kept by the early-out path).
    pub is_visible: i32,
    /// `shState->graphics().width()` / `height()`.
    pub screen_width: i32,
    pub screen_height: i32,
}

impl Default for Frame {
    /// `ChildPublic()`: a Window marker (`realZoom` -1), visible, nothing bound.
    fn default() -> Self {
        Frame {
            real_offset: Vec2i::default(),
            real_zoom: Vec2::new(-1.0, -1.0),
            offset: Vec2::default(),
            zoom: Vec2::new(-1.0, -1.0),
            width: 0,
            height: 0,
            real_src_rect: IntRect::default(),
            src_rect: IntRect::default(),
            scene_rect: IntRect::default(),
            has_scene_rect: 0,
            scene_orig: Vec2i::default(),
            has_scene_orig: 0,
            x: 0,
            y: 0,
            wrap: 0,
            mirrored: 0,
            angle: 0.0,
            wave_amp: 0,
            is_visible: 1,
            screen_width: 0,
            screen_height: 0,
        }
    }
}

impl Frame {
    /// The `ChildPublic` a fresh child starts with: `width`/`height` and both
    /// source rects from the parent. Scene, screen and zoom are the lead's to
    /// fill in before the first [`Child::update`]; zoom starts at -1 (Window).
    pub fn initial(parent_width: i32, parent_height: i32) -> Self {
        let full = IntRect::new(0, 0, parent_width, parent_height);
        Frame {
            width: parent_width,
            height: parent_height,
            real_src_rect: full,
            src_rect: full,
            ..Frame::default()
        }
    }
}

/// The `ChildPublic` values `childUpdate` writes: lead copies them back.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Output {
    pub offset: Vec2,
    pub zoom: Vec2,
    pub src_rect: IntRect,
    pub is_visible: i32,
}

/// One `stretchBlt(dst, parent, src, opacity)`: `src` in parent coordinates,
/// `dst` in child coordinates. The stretch is `dst` size over `src` size.
/// The C++ never mirrors through a copy: sprite mirroring is done by moving
/// the source position and `Output::src_rect`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyOp {
    pub src: IntRect,
    pub dst: IntRect,
    pub opacity: i32,
}

/// The result of one [`Child::update`].
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub output: Output,
    /// The child texture must be rebuilt: clear it, then run `copies` in order.
    /// `copies` is empty unless this is set.
    pub rebuild: bool,
    pub copies: Vec<CopyOp>,
}

impl Update {
    fn idle(output: Output) -> Self {
        Update {
            output,
            rebuild: false,
            copies: Vec::new(),
        }
    }
}

/// What `spawnChild` needs: the parent's (`this`) lores size, the hires size
/// when `has_hires` is set (`p->selfHires`), `HostRender::maxTexSize()` and
/// the graphics size.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpawnRequest {
    pub parent_width: i32,
    pub parent_height: i32,
    pub has_hires: i32,
    pub hires_width: i32,
    pub hires_height: i32,
    pub max_tex_size: i32,
    pub screen_width: i32,
    pub screen_height: i32,
}

/// The sizes `spawnChild` allocates. The child (lores when hires) is
/// `child_width` x `child_height`; a hires partner is `hires_*` when
/// `has_hires` is set. The child's `ChildPrivate` uses the child size.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpawnPlan {
    pub child_width: i32,
    pub child_height: i32,
    pub has_hires: i32,
    pub hires_width: i32,
    pub hires_height: i32,
}

/// Why [`plan_spawn`] refused a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    /// A hires parent of zero width or height: the C++ divides by it.
    ZeroParentSize,
}

/// `Bitmap::spawnChild`'s size planning.
///
/// Without hires the child is the parent clamped to `max_tex_size` in each
/// axis. With hires the child's hires side is clamped the same way, and the
/// lores side is that hires size scaled by
/// `min(max_ratio, max(hires / parent) )`, where `max_ratio` is the smaller
/// of `child / screen` per axis. The integer division for `max(hires /
/// parent)` is the C++'s (`int / int`).
pub fn plan_spawn(req: &SpawnRequest) -> Result<SpawnPlan, PlanError> {
    if !flag(req.has_hires) {
        return Ok(SpawnPlan {
            child_width: i32::min(req.parent_width, req.max_tex_size),
            child_height: i32::min(req.parent_height, req.max_tex_size),
            has_hires: 0,
            hires_width: 0,
            hires_height: 0,
        });
    }
    if req.parent_width == 0 || req.parent_height == 0 {
        return Err(PlanError::ZeroParentSize);
    }

    let child_width = i32::min(req.hires_width, req.max_tex_size);
    let child_height = i32::min(req.hires_height, req.max_tex_size);

    // `std::max(int, int)`, then widened to double.
    let by_size = i32::max(
        req.hires_width / req.parent_width,
        req.hires_height / req.parent_height,
    ) as f64;
    let max_ratio = c_min(
        child_width as f64 / req.screen_width as f64,
        child_height as f64 / req.screen_height as f64,
    );
    let scaling = c_min(max_ratio, by_size);

    // `lround` rounds half away from zero, as `f64::round` does.
    let lores_width = (scaling * child_width as f64).round() as i32;
    let lores_height = (scaling * child_height as f64).round() as i32;

    Ok(SpawnPlan {
        child_width: lores_width,
        child_height: lores_height,
        has_hires: 1,
        hires_width: child_width,
        hires_height: child_height,
    })
}

/// The `ChildPrivate` state of one child, plus the parent's and child's sizes
/// that `childUpdate` reads through `width()`/`height()`.
///
/// Dropped from `ChildPrivate` because nothing reads them: `currentZoom`
/// (written only by the constructor), `currentBushDepth` and the private
/// `angle`.
#[derive(Debug, Clone)]
pub struct Child {
    /// `width()` / `height()` of the child bitmap (lores when hires).
    child_width: i32,
    child_height: i32,
    /// `parent->width()` / `height()`.
    parent_width: i32,
    parent_height: i32,
    /// `parentPos`: where in the parent the child's content starts.
    parent_pos: Vec2i,
    /// `srcRect` (private): the parent region the child was last built from.
    src_rect: IntRect,
    /// `oldSrcRect`: the `realSrcRect` seen last time.
    old_src_rect: IntRect,
    /// `dirty`: the parent was modified; rebuild on the next update.
    dirty: bool,
    /// `maxShrink`: the shrink at which the whole parent fits the child.
    max_shrink: Vec2,
    /// `currentShrink`: the shrink of the last rebuild.
    current_shrink: Vec2,
    /// `mirrored`: the sprite's mirror flag at the last update.
    mirrored: bool,
    /// `oldVR`: the visible rect at the last update.
    old_vr: IntRect,
    /// `oldOff`: the real offset at the last update.
    old_off: Vec2i,
}

impl Child {
    /// `ChildPrivate(self, parent)`: a child texture of `child_width` x
    /// `child_height` over a parent of `parent_width` x `parent_height`.
    /// Starts dirty, so the first update rebuilds it.
    pub fn new(child_width: i32, child_height: i32, parent_width: i32, parent_height: i32) -> Self {
        Child {
            child_width,
            child_height,
            parent_width,
            parent_height,
            parent_pos: Vec2i::default(),
            src_rect: IntRect::default(),
            old_src_rect: IntRect::new(0, 0, parent_width, parent_height),
            dirty: true,
            max_shrink: Vec2::new(
                child_width as f32 / parent_width as f32,
                child_height as f32 / parent_height as f32,
            ),
            current_shrink: Vec2::new(1.0, 1.0),
            mirrored: false,
            old_vr: IntRect::default(),
            old_off: Vec2i::default(),
        }
    }

    /// The parent's `modified` signal (`childDirty`).
    pub fn mark_parent_modified(&mut self) {
        self.dirty = true;
    }

    /// `Bitmap::childUpdate` for one frame.
    pub fn update(&mut self, f: &Frame) -> Update {
        let mut out = Output {
            offset: f.offset,
            zoom: f.zoom,
            src_rect: f.src_rect,
            is_visible: f.is_visible,
        };

        let is_window = f.real_zoom.x == -1.0;
        let is_plane = flag(f.wrap);
        let is_sprite = !is_window && !is_plane;

        if f.real_zoom.x == 0.0 || f.real_zoom.y == 0.0 {
            out.is_visible = 0;
            return Update::idle(out);
        }

        // `viewportRect` starts as the screen, cut to the scene.
        let screen = IntRect::new(0, 0, f.screen_width, f.screen_height);
        let scene = (flag(f.has_scene_rect) && flag(f.has_scene_orig))
            .then_some((f.scene_rect, f.scene_orig));
        let viewport = scene.and_then(|(rect, _)| intersect(screen, rect));
        let (Some((scene_rect, scene_orig)), Some(mut viewport)) = (scene, viewport) else {
            out.zoom = f.real_zoom;
            out.is_visible = 0;
            return Update::idle(out);
        };

        if is_window {
            viewport.x = scene_rect.x;
            viewport.y = scene_rect.y;
            let window = IntRect::new(
                f.x + viewport.x - scene_orig.x,
                f.y + viewport.y - scene_orig.y,
                f.width,
                f.height,
            );
            let Some(hit) = intersect(viewport, window) else {
                out.is_visible = 0;
                return Update::idle(out);
            };
            viewport = IntRect {
                x: i32::min(0, window.x),
                y: i32::min(0, window.y),
                ..hit
            };
        }

        let mut update_needed = self.dirty;

        let mut visible = viewport;
        let real_zoom = Vec2::new(f.real_zoom.x.abs(), f.real_zoom.y.abs());
        let mut shrink = Vec2::new(1.0, 1.0);

        let mut adjusted = f.real_src_rect;
        if is_sprite {
            if f.real_src_rect.x < 0 {
                adjusted.w += f.real_src_rect.x;
            }
            if f.real_src_rect.y < 0 {
                adjusted.h += f.real_src_rect.y;
            }
            adjusted.x = c_clamp(adjusted.x, 0, self.parent_width);
            adjusted.y = c_clamp(adjusted.y, 0, self.parent_height);
            adjusted.w = c_clamp(adjusted.w, 0, f.width - adjusted.x);
            adjusted.h = c_clamp(adjusted.h, 0, f.height - adjusted.y);

            if adjusted.w == 0 || adjusted.h == 0 {
                out.is_visible = 0;
                return Update::idle(out);
            }
        }

        if is_plane || is_sprite {
            visible.x = f.x - scene_orig.x + scene_rect.x.min(0);
            visible.y = f.y - scene_orig.y + scene_rect.y.min(0);

            if f.angle != 0.0 {
                // Rotate clockwise around the visible rect's origin, then
                // take the float rect's position truncated to int.
                let t = rotate_rect(
                    visible.pos(),
                    -f.angle,
                    IntRect::new(0, 0, visible.w, visible.h),
                );
                visible = IntRect::new(
                    ((-t.x).floor() + visible.x as f32) as i32,
                    ((-t.y).floor() + visible.y as f32) as i32,
                    t.w as i32,
                    t.h as i32,
                );
            }

            if f.wave_amp > 0 {
                // The wave is rotated too, as RGSS does not; one pixel of slack
                // keeps its edge from poking through.
                visible.x += f.wave_amp + 1;
                visible.w += f.wave_amp * 2 + 2;
            }

            // maxShrink: a sprite's is recomputed (the whole sprite fits the
            // child); a plane's is cached from construction.
            let max_shrink = if is_sprite {
                Vec2::new(
                    c_min(self.child_width as f32 / adjusted.w as f32, 1.0),
                    c_min(self.child_height as f32 / adjusted.h as f32, 1.0),
                )
            } else {
                self.max_shrink
            };
            shrink.x = c_clamp(
                i32::min(self.child_width, adjusted.w) as f32 * real_zoom.x / visible.w as f32,
                max_shrink.x,
                1.0,
            );
            shrink.y = c_clamp(
                i32::min(self.child_height, adjusted.h) as f32 * real_zoom.y / visible.h as f32,
                max_shrink.y,
                1.0,
            );

            out.zoom.x = real_zoom.x / shrink.x;
            out.zoom.y = real_zoom.y / shrink.y;
            if shrink != self.current_shrink {
                update_needed = true;
            }

            visible.x = (visible.x as f32 / real_zoom.x).round() as i32;
            visible.y = (visible.y as f32 / real_zoom.y).round() as i32;
            visible.w = (visible.w as f32 / real_zoom.x).ceil() as i32;
            visible.h = (visible.h as f32 / real_zoom.y).ceil() as i32;
            if is_plane {
                visible.x = -wrap_range(-visible.x, 0, adjusted.w);
                visible.y = -wrap_range(-visible.y, 0, adjusted.h);
            }
        }

        let mut real_ox = f.real_offset.x;
        let mut real_oy = f.real_offset.y;
        if is_sprite {
            if f.real_src_rect.x < 0 {
                real_ox += f.real_src_rect.x;
            }
            if f.real_src_rect.y < 0 {
                real_oy += f.real_src_rect.y;
            }
        }

        // Nothing changed: the published values stand.
        if !update_needed
            && self.old_vr == visible
            && self.old_off == Vec2i::new(real_ox, real_oy)
            && (is_plane
                || (self.mirrored == flag(f.mirrored) && f.real_src_rect == self.old_src_rect))
        {
            return Update::idle(out);
        }
        self.old_off = Vec2i::new(real_ox, real_oy);
        self.old_vr = visible;

        if !is_plane {
            // Doubling the position makes the source rect sit at the origin of
            // the visible rect (mkxp's "zeroed out position" trick).
            let mut tmp = IntRect::new(
                visible.x * 2 - real_ox,
                visible.y * 2 - real_oy,
                adjusted.w,
                adjusted.h,
            );
            if !has_intersection(visible, tmp) {
                out.is_visible = 0;
                return Update::idle(out);
            }
            if f.angle != 0.0 {
                // A rotated viewport leaves slivers in bounds, so the source is
                // rotated too and tested against the unrotated viewport.
                tmp.x = ((-real_ox) as f32 * real_zoom.x).floor() as i32;
                tmp.y = ((-real_oy) as f32 * real_zoom.y).floor() as i32;
                tmp.w = (tmp.w as f32 * real_zoom.x).ceil() as i32;
                // Sic: the C++ scales the height by realZoom.x.
                tmp.h = (tmp.h as f32 * real_zoom.x).ceil() as i32;
                let t = rotate_rect(Vec2i::new(0, 0), f.angle, tmp);
                let origin = Vec2i::new(
                    f.x - scene_orig.x + scene_rect.x.min(0),
                    f.y - scene_orig.y + scene_rect.y.min(0),
                );
                tmp = IntRect::new(
                    (t.x.floor() + origin.x as f32) as i32,
                    (t.y.floor() + origin.y as f32) as i32,
                    t.w as i32,
                    t.h as i32,
                );
                if !has_intersection(viewport, tmp) {
                    out.is_visible = 0;
                    return Update::idle(out);
                }
            }
        }

        out.is_visible = 1;

        let self_w = (self.child_width as f32 / shrink.x).round() as i32;
        let self_h = (self.child_height as f32 / shrink.y).round() as i32;

        let overflow_x = i32::max(self_w - visible.w, 0);
        let overflow_y = i32::max(self_h - visible.h, 0);

        let min_ox = self.parent_pos.x;
        let min_oy = self.parent_pos.y;
        let max_ox = min_ox + overflow_x;
        let max_oy = min_oy + overflow_y;
        let max_ox2 = wrap_range(max_ox, 0, adjusted.w);
        let max_oy2 = wrap_range(max_oy, 0, adjusted.h);

        let mut adj_ox = -visible.x + real_ox;
        let mut adj_oy = -visible.y + real_oy;

        // Starts from the last stored position.
        let mut new_pos = self.parent_pos;

        if is_plane {
            adj_ox = wrap_range(adj_ox, 0, adjusted.w);
            adj_oy = wrap_range(adj_oy, 0, adjusted.h);
        }

        for _ in 0..2 {
            if update_needed
                || (adj_ox < min_ox && (!is_plane || max_ox2 == max_ox || adj_ox > max_ox2))
                || adj_ox > max_ox
            {
                new_pos.x = if self_w >= adjusted.w {
                    0
                } else {
                    adj_ox - overflow_x / 2
                };
                if !is_plane {
                    new_pos.x = c_clamp(new_pos.x, 0, i32::max(adjusted.w - self_w, 0));
                }
            }
            if update_needed
                || (adj_oy < min_oy && (!is_plane || max_oy2 == max_oy || adj_oy > max_oy2))
                || adj_oy > max_oy
            {
                new_pos.y = if self_h >= adjusted.h {
                    0
                } else {
                    adj_oy - overflow_y / 2
                };
                if !is_plane {
                    new_pos.y = c_clamp(new_pos.y, 0, i32::max(adjusted.h - self_h, 0));
                }
            }
            if update_needed {
                self.parent_pos = new_pos;
            }
            // If x or y moved, go round once more to settle the other axis.
            if new_pos != self.parent_pos {
                update_needed = true;
            } else {
                break;
            }
        }

        if !is_sprite {
            out.offset.x = (real_ox - new_pos.x) as f32;
            out.offset.y = (real_oy - new_pos.y) as f32;
        }

        if is_plane {
            out.offset.x =
                wrap_range((out.offset.x - visible.x as f32) as i32, 0, adjusted.w) as f32;
            out.offset.y =
                wrap_range((out.offset.y - visible.y as f32) as i32, 0, adjusted.h) as f32;

            // Kept a float so zoomed planes land almost exactly.
            out.offset.x *= real_zoom.x;
            out.offset.y *= real_zoom.y;

            out.offset.x -= scene_orig.x as f32;
            out.offset.y -= scene_orig.y as f32;

            out.offset.x += scene_rect.x.min(0) as f32;
            out.offset.y += scene_rect.y.min(0) as f32;
        } else if is_sprite {
            if !update_needed && self.old_src_rect != f.real_src_rect {
                if self.src_rect.encloses(adjusted) {
                    let r = f.real_src_rect;
                    let p = self.src_rect;
                    out.src_rect = IntRect::new(r.x - p.x, r.y - p.y, r.w, r.h);
                    out.src_rect.x = (out.src_rect.x as f32 * shrink.x).floor() as i32;
                    out.src_rect.y = (out.src_rect.y as f32 * shrink.y).floor() as i32;
                    out.src_rect.w = (out.src_rect.w as f32 * shrink.x).round() as i32;
                    out.src_rect.h = (out.src_rect.h as f32 * shrink.y).round() as i32;
                } else {
                    update_needed = true;
                }
            }
            self.old_src_rect = f.real_src_rect;

            // Sprites keep their offsets as floats; the subimage is placed by
            // srcRect, which keeps wave and bush effects simple.
            out.offset.x = f.real_offset.x as f32 * shrink.x;
            out.offset.y = f.real_offset.y as f32 * shrink.y;

            let mirrored = flag(f.mirrored);
            if mirrored {
                new_pos.x = i32::max(adjusted.w - self_w, 0) - new_pos.x;
            }
            if self.mirrored != mirrored && self_w != adjusted.w {
                update_needed = true;
            }
            self.mirrored = mirrored;
        }

        let mut rebuild = false;
        let mut copies = Vec::new();
        if update_needed {
            if is_plane {
                new_pos.x = wrap_range(new_pos.x, 0, adjusted.w);
                new_pos.y = wrap_range(new_pos.y, 0, adjusted.h);
            }

            let mut base = IntRect::new(
                new_pos.x + adjusted.x,
                new_pos.y + adjusted.y,
                i32::min(self_w, adjusted.w - new_pos.x),
                i32::min(self_h, adjusted.h - new_pos.y),
            );

            if is_sprite {
                let delta_w = self_w - base.w;
                let delta_h = self_h - base.h;

                if delta_w != 0 {
                    base.x = c_clamp(
                        base.x - (delta_w as f32 / 2.0).ceil() as i32,
                        0,
                        self.parent_width - self_w,
                    );
                    base.w = self_w;
                }
                if delta_h != 0 {
                    base.y = c_clamp(
                        base.y - (delta_h as f32 / 2.0).ceil() as i32,
                        0,
                        self.parent_height - self_h,
                    );
                    base.h = self_h;
                }

                if adjusted.w > base.w && self.mirrored {
                    let x = ((f.real_src_rect.x + f.real_src_rect.w) - (base.x + base.w)) as f32;
                    out.src_rect.x = ((c_min(f.real_src_rect.x, 0) as f32 - x) * shrink.x) as i32;
                } else {
                    out.src_rect.x = ((f.real_src_rect.x - base.x) as f32 * shrink.x) as i32;
                }
                out.src_rect.w = (f.real_src_rect.w as f32 * shrink.x) as i32;
                out.src_rect.y = ((f.real_src_rect.y - base.y) as f32 * shrink.y) as i32;
                out.src_rect.h = (f.real_src_rect.h as f32 * shrink.y) as i32;

                self.src_rect = base;
            }

            // The base piece, then the pieces that wrap around the parent.
            let mut subrects = vec![base];
            let mut loc_num = 1;
            if is_plane && base.w < self_w {
                loc_num *= 2;
                subrects.push(IntRect::new(0, base.y, self_w - base.w, base.h));
            }
            if is_plane && base.h < self_h {
                loc_num *= 2;
                subrects.push(IntRect::new(base.x, 0, base.w, self_h - base.h));
            }
            if loc_num == 4 {
                subrects.push(IntRect::new(0, 0, self_w - base.w, self_h - base.h));
            }

            // The base piece is placed at 0,0; the others follow the sizes
            // placed before them.
            let mut buffer_x = 0;
            let mut buffer_y = 0;
            for src in subrects {
                let dst = IntRect::new(
                    if src.x == base.x { 0 } else { buffer_x },
                    if src.y == base.y { 0 } else { buffer_y },
                    if src.x == base.x {
                        (src.w as f32 * shrink.x).round() as i32
                    } else {
                        self_w - buffer_x
                    },
                    if src.y == base.y {
                        (src.h as f32 * shrink.y).round() as i32
                    } else {
                        self_h - buffer_y
                    },
                );
                if buffer_x == 0 {
                    buffer_x = dst.w;
                    buffer_y = dst.h;
                }
                copies.push(CopyOp {
                    src,
                    dst,
                    opacity: 255,
                });
            }

            self.dirty = false;
            self.current_shrink = shrink;
            rebuild = true;
        }

        Update {
            output: out,
            rebuild,
            copies,
        }
    }
}

/// `flag(v)`: a C-style flag is set when nonzero.
fn flag(v: i32) -> bool {
    v != 0
}

/// `clamp<T>(value, min, max)` from `util.h`: checks `< min` first, then `> max`.
fn c_clamp<T: PartialOrd>(value: T, min: T, max: T) -> T {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// `std::min(a, b)`: `(b < a) ? b : a`.
fn c_min<T: PartialOrd>(a: T, b: T) -> T {
    if b < a { b } else { a }
}

/// `wrapRange(value, min, max)` from `util.h`. Maps `value` into `[min, max)`
/// by wrapping. A `max` of `min` or less has no meaning here (the C++ divides
/// by zero or loops forever); it returns `min`.
pub fn wrap_range(value: i32, min: i32, max: i32) -> i32 {
    if value >= min && value < max {
        return value;
    }
    let span = max - min;
    if span <= 0 {
        return min;
    }
    // The C++ adds `span` until the value is non-negative, then takes `%`;
    // for a positive span that is `rem_euclid`.
    (value - min).rem_euclid(span) + min
}

/// Intersection of two rects: `None` when either is empty or the overlap is.
fn intersect(a: IntRect, b: IntRect) -> Option<IntRect> {
    if is_empty(a) || is_empty(b) {
        return None;
    }
    let min_x = a.x.max(b.x);
    let max_x = (a.x + a.w).min(b.x + b.w);
    let min_y = a.y.max(b.y);
    let max_y = (a.y + a.h).min(b.y + b.h);
    let w = max_x - min_x;
    let h = max_y - min_y;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(IntRect::new(min_x, min_y, w, h))
}

/// Whether two rects overlap.
fn has_intersection(a: IntRect, b: IntRect) -> bool {
    intersect(a, b).is_some()
}

fn is_empty(r: IntRect) -> bool {
    r.w <= 0 || r.h <= 0
}

/// `rotate_point` from `rotate-rect.h`: counter-clockwise around `origin`
/// in the y-down frame, in `f32` as the C++ does it.
fn rotate_point(origin: Vec2, angle: f32, point: Vec2) -> Vec2 {
    let s = angle.sin();
    let c = angle.cos();
    let px = point.x - origin.x;
    let py = point.y - origin.y;
    let xnew = px * c - py * s;
    let ynew = px * s + py * c;
    Vec2::new(xnew + origin.x, ynew + origin.y)
}

/// `rotate_rect` from `rotate-rect.h`: the bounding box of `source` rotated
/// by `rotation` degrees around `origin`. The angle is computed in `double`
/// and rounded to `float`, as `-rotation * M_PI / 180.0f` is.
fn rotate_rect(origin: Vec2i, rotation: f32, source: IntRect) -> FloatRect {
    let angle = ((-rotation) as f64 * PI / 180.0) as f32;
    let origin = Vec2::new(origin.x as f32, origin.y as f32);

    let pos = source.pos();
    let p1 = rotate_point(origin, angle, Vec2::new(pos.x as f32, pos.y as f32));
    let p2 = rotate_point(
        origin,
        angle,
        Vec2::new((pos.x + source.w) as f32, pos.y as f32),
    );
    let p3 = rotate_point(
        origin,
        angle,
        Vec2::new(pos.x as f32, (pos.y + source.h) as f32),
    );
    let p4 = rotate_point(
        origin,
        angle,
        Vec2::new((pos.x + source.w) as f32, (pos.y + source.h) as f32),
    );

    let min_x = c_min(c_min(p1.x, p2.x), c_min(p3.x, p4.x));
    let min_y = c_min(c_min(p1.y, p2.y), c_min(p3.y, p4.y));
    let max_x = c_max(c_max(p1.x, p2.x), c_max(p3.x, p4.x));
    let max_y = c_max(c_max(p1.y, p2.y), c_max(p3.y, p4.y));

    FloatRect {
        x: min_x,
        y: min_y,
        w: max_x.ceil() - min_x.floor(),
        h: max_y.ceil() - min_y.floor(),
    }
}

/// `std::max(a, b)`: `(a < b) ? b : a`.
fn c_max<T: PartialOrd>(a: T, b: T) -> T {
    if a < b { b } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: i32 = 640;

    /// A frame over a whole 640x480 screen, zoom 1, no offset.
    fn scene_frame(parent: i32) -> Frame {
        Frame {
            real_zoom: Vec2::new(1.0, 1.0),
            scene_rect: IntRect::new(0, 0, SCREEN, 480),
            has_scene_rect: 1,
            scene_orig: Vec2i::new(0, 0),
            has_scene_orig: 1,
            screen_width: SCREEN,
            screen_height: 480,
            ..Frame::initial(parent, parent)
        }
    }

    fn with_scene(mut f: Frame, rect: IntRect) -> Frame {
        f.scene_rect = rect;
        f
    }

    /// Every copy reads inside the parent and writes inside the child.
    fn assert_copies_inside(u: &Update, child: (i32, i32), parent: (i32, i32)) {
        for c in &u.copies {
            assert!(c.src.x >= 0 && c.src.y >= 0, "src origin {c:?}");
            assert!(
                c.src.x + c.src.w <= parent.0 && c.src.y + c.src.h <= parent.1,
                "src {c:?}"
            );
            assert!(c.dst.x >= 0 && c.dst.y >= 0, "dst origin {c:?}");
            assert!(
                c.dst.x + c.dst.w <= child.0 && c.dst.y + c.dst.h <= child.1,
                "dst {c:?}"
            );
            assert_eq!(c.opacity, 255);
        }
    }

    #[test]
    fn wrap_range_matches_the_c_loop() {
        // The C++ adds `max` until non-negative, then takes `%`.
        fn c_wrap(value: i32, min: i32, max: i32) -> i32 {
            if value >= min && value < max {
                return value;
            }
            let mut v = value - min;
            let m = max - min;
            while v < 0 {
                v += m;
            }
            (v % m) + min
        }
        for min in [-7, -1, 0, 3] {
            for span in [1, 2, 5, 64] {
                for value in -300..300 {
                    assert_eq!(
                        wrap_range(value, min, min + span),
                        c_wrap(value, min, min + span),
                        "value {value} min {min} span {span}"
                    );
                }
            }
        }
        assert_eq!(wrap_range(-1, 0, 64), 63);
        assert_eq!(wrap_range(64, 0, 64), 0);
        assert_eq!(wrap_range(-65, 0, 64), 63);
        assert_eq!(wrap_range(-11, -10, 10), 9);
        assert_eq!(wrap_range(5, 0, 0), 0, "degenerate span returns min");
    }

    #[test]
    fn c_clamp_checks_min_before_max() {
        assert_eq!(c_clamp(0.5f32, 1.0, 0.8), 1.0);
        assert_eq!(c_clamp(2.0f32, 0.0, 1.0), 1.0);
        assert_eq!(c_clamp(0.25f32, 0.0, 1.0), 0.25);
    }

    #[test]
    fn rotate_rect_zero_angle_is_identity() {
        let r = rotate_rect(Vec2i::new(0, 0), 0.0, IntRect::new(3, 4, 10, 20));
        assert_eq!(
            r,
            FloatRect {
                x: 3.0,
                y: 4.0,
                w: 10.0,
                h: 20.0
            }
        );
    }

    #[test]
    fn rotate_rect_quarter_turn_swaps_extents() {
        // A 10x20 rect turned a quarter turn is about 20 wide and 10 tall;
        // float noise in cos(90 deg) moves the floor/ceil edges by a pixel.
        let r = rotate_rect(Vec2i::new(0, 0), 90.0, IntRect::new(0, 0, 10, 20));
        assert!((r.w - 20.0).abs() <= 1.0, "{r:?}");
        assert!((r.h - 10.0).abs() <= 1.0, "{r:?}");
    }

    #[test]
    fn spawn_plain_clamps_to_max_texture() {
        let plan = plan_spawn(&SpawnRequest {
            parent_width: 8192,
            parent_height: 8192,
            max_tex_size: 4096,
            screen_width: 640,
            screen_height: 480,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            plan,
            SpawnPlan {
                child_width: 4096,
                child_height: 4096,
                has_hires: 0,
                hires_width: 0,
                hires_height: 0
            }
        );
    }

    #[test]
    fn spawn_plain_small_parent_keeps_size() {
        let plan = plan_spawn(&SpawnRequest {
            parent_width: 64,
            parent_height: 48,
            max_tex_size: 4096,
            ..Default::default()
        })
        .unwrap();
        assert_eq!((plan.child_width, plan.child_height), (64, 48));
    }

    #[test]
    fn spawn_hires_scales_lores_by_screen_ratio() {
        // max(4096/1024, 3072/768) = 4; max ratio = min(4096/1280, 3072/720) = 3.2
        // so the scale is 3.2 and the lores side is lround(3.2 * size).
        let plan = plan_spawn(&SpawnRequest {
            parent_width: 1024,
            parent_height: 768,
            has_hires: 1,
            hires_width: 4096,
            hires_height: 3072,
            max_tex_size: 4096,
            screen_width: 1280,
            screen_height: 720,
        })
        .unwrap();
        assert_eq!(
            plan,
            SpawnPlan {
                child_width: 13107,
                child_height: 9830,
                has_hires: 1,
                hires_width: 4096,
                hires_height: 3072
            }
        );
    }

    #[test]
    fn spawn_hires_clamps_huge_tileset_to_max_texture() {
        let plan = plan_spawn(&SpawnRequest {
            parent_width: 2048,
            parent_height: 2048,
            has_hires: 1,
            hires_width: 8192,
            hires_height: 8192,
            max_tex_size: 4096,
            screen_width: 640,
            screen_height: 480,
        })
        .unwrap();
        // Hires side clamped to 4096; the lores scale is min(6.4, 4) = 4.
        assert_eq!((plan.hires_width, plan.hires_height), (4096, 4096));
        assert_eq!((plan.child_width, plan.child_height), (16384, 16384));
    }

    #[test]
    fn spawn_hires_zero_parent_is_refused() {
        let req = SpawnRequest {
            parent_width: 0,
            parent_height: 10,
            has_hires: 1,
            hires_width: 10,
            hires_height: 10,
            max_tex_size: 4096,
            screen_width: 640,
            screen_height: 480,
        };
        assert_eq!(plan_spawn(&req), Err(PlanError::ZeroParentSize));
    }

    #[test]
    fn plane_default_copies_whole_parent() {
        let mut child = Child::new(64, 64, 64, 64);
        let mut f = scene_frame(64);
        f.wrap = 1;
        let u = child.update(&f);
        assert!(u.rebuild);
        assert_eq!(u.output.is_visible, 1);
        assert_eq!(u.output.zoom, Vec2::new(1.0, 1.0));
        assert_eq!(u.output.offset, Vec2::new(0.0, 0.0));
        assert_eq!(
            u.copies,
            vec![CopyOp {
                src: IntRect::new(0, 0, 64, 64),
                dst: IntRect::new(0, 0, 64, 64),
                opacity: 255
            }]
        );
    }

    #[test]
    fn plane_offset_wraps_into_parent_width() {
        let mut child = Child::new(64, 64, 64, 64);
        let mut f = scene_frame(64);
        f.wrap = 1;
        f.real_offset = Vec2i::new(100, 0);
        let u = child.update(&f);
        // wrapRange(100, 0, 64) = 36
        assert_eq!(u.output.offset.x, 36.0);
        assert_eq!(u.output.offset.y, 0.0);
    }

    #[test]
    fn plane_wrap_splits_copy_at_parent_edge() {
        // A 32x32 plane over a 64x64 parent. parentPos = -6 on both axes, so the
        // base piece is the parent's last 6 pixels and the rest wraps to 0.
        let mut child = Child::new(32, 32, 64, 64);
        let mut f = with_scene(scene_frame(64), IntRect::new(0, 0, 20, 20));
        f.wrap = 1;
        f.screen_width = 640;
        let u = child.update(&f);
        assert!(u.rebuild);
        assert_eq!(u.output.offset, Vec2::new(6.0, 6.0));
        assert_eq!(u.output.zoom, Vec2::new(1.0, 1.0));
        assert_eq!(
            u.copies,
            vec![
                CopyOp {
                    src: IntRect::new(58, 58, 6, 6),
                    dst: IntRect::new(0, 0, 6, 6),
                    opacity: 255
                },
                CopyOp {
                    src: IntRect::new(0, 58, 26, 6),
                    dst: IntRect::new(6, 0, 26, 6),
                    opacity: 255
                },
                CopyOp {
                    src: IntRect::new(58, 0, 6, 26),
                    dst: IntRect::new(0, 6, 6, 26),
                    opacity: 255
                },
                CopyOp {
                    src: IntRect::new(0, 0, 26, 26),
                    dst: IntRect::new(6, 6, 26, 26),
                    opacity: 255
                },
            ]
        );
        assert_copies_inside(&u, (32, 32), (64, 64));
    }

    #[test]
    fn plane_shrinks_to_max_shrink_and_scales_copy() {
        // 64 parent into 32 child: maxShrink is 0.5, the clamp picks it, zoom doubles.
        let mut child = Child::new(32, 32, 64, 64);
        let mut f = scene_frame(64);
        f.wrap = 1;
        let u = child.update(&f);
        assert_eq!(u.output.zoom, Vec2::new(2.0, 2.0));
        assert_eq!(
            u.copies,
            vec![CopyOp {
                src: IntRect::new(0, 0, 64, 64),
                dst: IntRect::new(0, 0, 32, 32),
                opacity: 255
            }]
        );
    }

    #[test]
    fn huge_tileset_plane_shrinks_to_half() {
        // 8192 parent into a 4096 child (max texture). A 10000 screen gives
        // shrink 4096/10000 = 0.41, clamped up to maxShrink 0.5, zoom 2.
        let mut child = Child::new(4096, 4096, 8192, 8192);
        let mut f = Frame {
            screen_width: 10000,
            screen_height: 10000,
            scene_rect: IntRect::new(0, 0, 10000, 10000),
            ..scene_frame(8192)
        };
        f.wrap = 1;
        let u = child.update(&f);
        assert_eq!(u.output.zoom, Vec2::new(2.0, 2.0));
        assert_eq!(
            u.copies,
            vec![CopyOp {
                src: IntRect::new(0, 0, 8192, 8192),
                dst: IntRect::new(0, 0, 4096, 4096),
                opacity: 255
            }]
        );
        assert_copies_inside(&u, (4096, 4096), (8192, 8192));
    }

    #[test]
    fn window_visible_copies_parent_into_window() {
        let mut child = Child::new(100, 50, 64, 64);
        let mut f = scene_frame(64);
        f.real_zoom = Vec2::new(-1.0, -1.0);
        f.width = 100;
        f.height = 50;
        f.x = 10;
        f.y = 20;
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 1);
        assert!(u.rebuild);
        assert_eq!(
            u.copies,
            vec![CopyOp {
                src: IntRect::new(0, 0, 64, 50),
                dst: IntRect::new(0, 0, 64, 50),
                opacity: 255
            }]
        );
        assert_eq!(u.output.offset, Vec2::new(0.0, 0.0));
    }

    #[test]
    fn window_partly_left_of_screen_is_visible() {
        let mut child = Child::new(100, 50, 64, 64);
        let mut f = scene_frame(64);
        f.real_zoom = Vec2::new(-1.0, -1.0);
        f.width = 100;
        f.height = 50;
        f.x = -30;
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 1);
        assert_eq!(u.copies.len(), 1);
    }

    #[test]
    fn window_off_screen_hides_and_keeps_zoom() {
        let mut child = Child::new(100, 50, 64, 64);
        let mut f = scene_frame(64);
        f.real_zoom = Vec2::new(-1.0, -1.0);
        f.width = 100;
        f.height = 50;
        f.x = 1000;
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 0);
        assert!(!u.rebuild);
        // A window that misses the viewport never sets zoom: it keeps the
        // published value (-1 from ChildPublic's constructor).
        assert_eq!(u.output.zoom, Vec2::new(-1.0, -1.0));
    }

    #[test]
    fn sprite_zoom_and_src_rect_for_half_size_child() {
        // A 64 sprite in a 32 child: shrink 0.5, zoom 2, srcRect 32x32.
        let mut child = Child::new(32, 32, 64, 64);
        let mut f = scene_frame(64);
        f.x = 100;
        f.y = 100;
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 1);
        assert_eq!(u.output.zoom, Vec2::new(2.0, 2.0));
        assert_eq!(u.output.src_rect, IntRect::new(0, 0, 32, 32));
        assert_eq!(
            u.copies,
            vec![CopyOp {
                src: IntRect::new(0, 0, 64, 64),
                dst: IntRect::new(0, 0, 32, 32),
                opacity: 255
            }]
        );
    }

    #[test]
    fn sprite_mirror_reads_the_right_half() {
        // Viewport 20 wide: shrink clamps to 1 and the 32 child shows 32 of the parent.
        let mut plain = Child::new(32, 32, 64, 64);
        let mut mirror = Child::new(32, 32, 64, 64);
        let mut f = with_scene(scene_frame(64), IntRect::new(0, 0, 20, 20));
        let u = plain.update(&f);
        assert_eq!(u.copies[0].src, IntRect::new(0, 0, 32, 32));
        assert_eq!(u.output.src_rect, IntRect::new(0, 0, 64, 64));

        f.mirrored = 1;
        let u = mirror.update(&f);
        assert_eq!(u.copies[0].src, IntRect::new(32, 0, 32, 32));
        assert_eq!(u.copies[0].dst, IntRect::new(0, 0, 32, 32));
        assert_eq!(u.output.src_rect, IntRect::new(0, 0, 64, 64));
    }

    #[test]
    fn sprite_wholly_outside_viewport_is_hidden() {
        let mut child = Child::new(32, 32, 64, 64);
        let mut f = scene_frame(64);
        f.x = -100;
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 0);
        assert!(!u.rebuild);
        // Zoom is published before the visibility test.
        assert_eq!(u.output.zoom, Vec2::new(2.0, 2.0));
    }

    #[test]
    fn sprite_partly_outside_viewport_stays_visible() {
        let mut child = Child::new(32, 32, 64, 64);
        let mut f = scene_frame(64);
        f.x = -30;
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 1);
    }

    #[test]
    fn sprite_with_empty_source_is_hidden() {
        let mut child = Child::new(32, 32, 64, 64);
        let mut f = scene_frame(64);
        f.real_src_rect = IntRect::new(0, 0, 0, 64);
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 0);
    }

    #[test]
    fn rotated_plane_rebuilds_inside_child() {
        let mut child = Child::new(32, 32, 64, 64);
        let mut f = scene_frame(64);
        f.wrap = 1;
        f.angle = 90.0;
        f.x = 200;
        f.y = 200;
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 1);
        assert!(u.rebuild);
        assert!(!u.copies.is_empty());
        assert_copies_inside(&u, (32, 32), (64, 64));
    }

    #[test]
    fn unchanged_frame_skips_rebuild() {
        let mut child = Child::new(64, 64, 64, 64);
        let mut f = scene_frame(64);
        f.wrap = 1;
        let first = child.update(&f);
        assert!(first.rebuild);
        let second = child.update(&f);
        assert!(!second.rebuild);
        assert!(second.copies.is_empty());
        assert_eq!(second.output, first.output);
    }

    #[test]
    fn parent_modified_forces_rebuild() {
        let mut child = Child::new(64, 64, 64, 64);
        let mut f = scene_frame(64);
        f.wrap = 1;
        child.update(&f);
        child.mark_parent_modified();
        let u = child.update(&f);
        assert!(u.rebuild);
        assert_eq!(u.copies.len(), 1);
    }

    #[test]
    fn missing_scene_hides_and_publishes_real_zoom() {
        let mut child = Child::new(64, 64, 64, 64);
        let mut f = scene_frame(64);
        f.has_scene_rect = 0;
        f.real_zoom = Vec2::new(2.0, 3.0);
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 0);
        assert_eq!(u.output.zoom, Vec2::new(2.0, 3.0));
        assert!(!u.rebuild);
    }

    #[test]
    fn zero_zoom_hides_and_keeps_published_zoom() {
        let mut child = Child::new(64, 64, 64, 64);
        let mut f = scene_frame(64);
        f.real_zoom = Vec2::new(0.0, 1.0);
        f.zoom = Vec2::new(5.0, 5.0);
        let u = child.update(&f);
        assert_eq!(u.output.is_visible, 0);
        assert_eq!(u.output.zoom, Vec2::new(5.0, 5.0));
        assert!(!u.rebuild);
    }

    /// The packet the facade fills (`MkxpzChildFrame`/`MkxpzChildOutput` in
    /// the old host ABI, whose `static_assert`s pin the same numbers from the
    /// C++ side): field by field, as the engine mirrors it.
    #[test]
    fn the_packet_layout_is_the_engine_mirror() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<Frame>(), 140);
        assert_eq!(offset_of!(Frame, real_offset), 0);
        assert_eq!(offset_of!(Frame, real_zoom), 8);
        assert_eq!(offset_of!(Frame, offset), 16);
        assert_eq!(offset_of!(Frame, zoom), 24);
        assert_eq!(offset_of!(Frame, width), 32);
        assert_eq!(offset_of!(Frame, real_src_rect), 40);
        assert_eq!(offset_of!(Frame, src_rect), 56);
        assert_eq!(offset_of!(Frame, scene_rect), 72);
        assert_eq!(offset_of!(Frame, has_scene_rect), 88);
        assert_eq!(offset_of!(Frame, scene_orig), 92);
        assert_eq!(offset_of!(Frame, has_scene_orig), 100);
        assert_eq!(offset_of!(Frame, angle), 120);
        assert_eq!(offset_of!(Frame, wave_amp), 124);
        assert_eq!(offset_of!(Frame, is_visible), 128);
        assert_eq!(offset_of!(Frame, screen_width), 132);
        assert_eq!(offset_of!(Frame, screen_height), 136);
        assert_eq!(size_of::<Output>(), 36);
        assert_eq!(offset_of!(Output, src_rect), 16);
        assert_eq!(offset_of!(Output, is_visible), 32);
    }

    /// The facade writes the output back into `ChildPublic` and sends it in
    /// again next frame: the same values come out, and nothing is rebuilt.
    #[test]
    fn a_published_output_round_trips_through_the_next_frame() {
        let mut child = Child::new(640, 480, 640, 480);
        let frame = scene_frame(640);
        let first = child.update(&frame);
        assert!(first.rebuild);
        let mut next = frame;
        next.offset = first.output.offset;
        next.zoom = first.output.zoom;
        next.src_rect = first.output.src_rect;
        next.is_visible = first.output.is_visible;
        let second = child.update(&next);
        assert_eq!(second.output, first.output);
        assert!(!second.rebuild);
        assert!(second.copies.is_empty());
    }

    #[test]
    fn frame_initial_matches_child_public_constructor() {
        let f = Frame::initial(640, 480);
        assert_eq!((f.width, f.height), (640, 480));
        assert_eq!(f.real_src_rect, IntRect::new(0, 0, 640, 480));
        assert_eq!(f.src_rect, IntRect::new(0, 0, 640, 480));
        assert_eq!(f.real_zoom, Vec2::new(-1.0, -1.0));
        assert_eq!(f.zoom, Vec2::new(-1.0, -1.0));
        assert_eq!(f.is_visible, 1);
        assert_eq!(f.has_scene_rect, 0);
    }
}
