//! The Graphics frame cycle: what a frame draws, in what order, and how it is
//! shown — `display/graphics.cpp`'s scene loops, `ScreenScene::composite`, the
//! swap and the older freeze / transition / fade frame bodies.
//!
//! The engine's `Graphics` calls these through `MkxpzHostFrame`
//! (the old host ABI), on the render thread, with the render lock held and
//! without the GVL, exactly where it used to run the loops itself. What it asks
//! for:
//!
//! - **the composite** — the frame is opened, the animated bitmaps step, every
//!   tilemap prepares, the screen's scene plan is drawn in order (a viewport
//!   recursively, inside its clip, its effects over its children; every other
//!   element described from its record), the hidden-flash early return, and the
//!   brightness dim over the finished picture;
//! - **the present** — the frame clock's speed and delay, the host's overlay,
//!   the window's swap and the frame count;
//! - **the same frame around a capture** — `Graphics.freeze`, a transition's
//!   frame, a fade's frozen picture and the message box's repaint.
//!
//! No behaviour is implemented twice: the plan, the clip, the effects and the
//! dim are the calls `scene_host` and `graphics_host` already answer, and the
//! drawing entries are `render`'s table calls without the C++ forwarding that
//! used to sit in front of them. A failure (a tilemap that cannot make a bitmap
//! static) is a status and a message; the C++ facade raises the engine's
//! `MKXPError` in its own frames, so no `throw` crosses this module.

use std::ffi::{c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

use susanoo_scene::item::{self, Item};
use susanoo_scene::quad::{self, RenderQuad};
use susanoo_scene::scene::Scene;

use crate::bitmap_host;
use crate::graphics_host::{self, op as graphics};
use crate::render;
use crate::render_frame;
use crate::scene_host;

/// `MKXPZ_RENDER_NORMAL`.
const NORMAL: i32 = quad::blend::NORMAL;

/* ---- the render frame the engine's `HostRender` used to forward ---------- */

/// Whether a frame is open and the renderer is there to take it: the engine's
/// `HostRender::frame()` (a frame open *and* `SusanooHost::render()` non-null).
fn drawing() -> bool {
    render_frame::is_open() && render::installed()
}

/// `HostRender::beginFrame`: nothing at all when there is no renderer (the
/// engine's early return, which left the bookkeeping closed); otherwise the
/// renderer's frame first, then the bookkeeping.
fn begin_frame(width: i32, height: i32) {
    if !render::installed() {
        return;
    }
    render::scene::begin(width, height);
    render_frame::begin(width, height);
}

/// `HostRender::endFrame`: the bookkeeping closes first, and the renderer is
/// handed the frame only when it was open and present before that.
fn end_frame() {
    let drawn = drawing();
    render_frame::end();
    if drawn {
        render::scene::end();
    }
}

/// `HostRender::screenQuad`: a quad over the whole screen, sampling the whole
/// texture for a snapshot and one texel otherwise, with neutral effects.
fn screen_quad(texture: i32, blend: i32) -> RenderQuad {
    let (width, height) = render_frame::size();
    let mut quad = RenderQuad::default();
    quad.dst[2] = width as f32;
    quad.dst[3] = height as f32;
    if texture == quad::SNAPSHOT {
        quad.src[2] = width as f32;
        quad.src[3] = height as f32;
    } else {
        quad.src[2] = 1.0;
        quad.src[3] = 1.0;
    }
    quad.tint = [1.0; 4];
    quad.bush[2] = 1.0;
    quad.texture = texture;
    quad.blend = blend;
    quad
}

/// `HostRender::flat`: a flat colour over the screen, clipped by the scene's
/// clip as every quad is.
fn flat(rgba: [f32; 4], blend: i32) {
    if !drawing() {
        return;
    }
    let mut quad = screen_quad(quad::WHITE, blend);
    quad.tint = rgba;
    render::scene::quad(&quad);
}

/// `HostRender::keepFrameQuad`: the frozen picture over the screen.
fn keep_frame_quad(slot: i32) {
    if !drawing() || slot <= 0 {
        return;
    }
    let quad = screen_quad(slot, NORMAL);
    render::scene::quad(&quad);
}

/// `HostRender::keepFrame`: keeps the frame the renderer just finished.
fn keep_frame(slot: i32) {
    if !render::installed() || slot <= 0 {
        return;
    }
    render::scene::keep(slot);
}

/// The items of a hosted element, submitted in the order the host described
/// them (`HostRender::submitItems`).
fn submit_items(items: &[Item]) {
    for item in items {
        match item.op {
            item::BEGIN_TARGET => {
                render::scene::begin_target(item.target[0], item.target[1], item.target[2]);
            }
            item::END_TARGET => render::scene::end_target(),
            item::SNAPSHOT => render::scene::snapshot(),
            _ => render::scene::quad(&item.quad),
        }
    }
}

/// One hosted element's frame (`drawHosted`): nothing is described when the
/// frame is not being drawn, as the engine returned before asking.
///
/// # Safety
/// `owner` is a live hosted record; `flags` is its plan entry's.
unsafe fn draw_hosted(owner: *mut c_void, flags: i32) {
    if !drawing() {
        return;
    }
    // SAFETY: the plan entry's owner is a live hosted record.
    submit_items(unsafe { scene_host::items(owner, flags) });
}

/// The items of a viewport's effects, submitted in order; a flash that hides
/// the viewport replaces its children, which is upstream's early return.
fn draw_items(items: &[Item]) {
    if !drawing() {
        return;
    }
    submit_items(items);
}

/// A hosted viewport's frame (`drawViewportRecord`): its rectangle becomes its
/// children's geometry first (a script may have changed the `Rect` in place, or
/// moved the origin), then the children are drawn inside its clip and the
/// effects over them.
///
/// # Safety
/// `record` is a live hosted viewport.
unsafe fn draw_viewport(record: *mut c_void) {
    // SAFETY: as documented.
    let children = unsafe { scene_host::viewport_scene(record) };
    if children.is_null() {
        return;
    }
    // SAFETY: a viewport's own scene record is live while the viewport is.
    if unsafe { scene_host::viewport_sync(record) } {
        // SAFETY: as documented; the children are its live members.
        unsafe { scene_host::notify_geometry(children) };
    }

    // SAFETY: as documented.
    let (clip, hides, effects) = unsafe { scene_host::viewport_drawing(record) };
    if hides {
        draw_items(effects);
        return;
    }

    if drawing() {
        render::scene::push_clip(clip);
    }
    // SAFETY: as documented.
    unsafe { draw_scene(children) };
    draw_items(effects);
    if drawing() {
        render::scene::pop_clip();
    }
}

/// A scene record's composition plan (`drawSceneRecord`): the visible members
/// in the host's draw order, a viewport drawing its own scene recursively and
/// every other element its record's frame.
///
/// # Safety
/// `record` is a live scene record and every member is a live record.
unsafe fn draw_scene(record: *mut Scene) {
    // SAFETY: as documented.
    for entry in unsafe { scene_host::plan(record) } {
        // SAFETY: a plan entry's owner is one of the scene's live records.
        if unsafe { scene_host::viewport_scene(entry.owner) }.is_null() {
            // SAFETY: as documented.
            unsafe { draw_hosted(entry.owner, entry.flags) };
        } else {
            // SAFETY: as documented.
            unsafe { draw_viewport(entry.owner) };
        }
    }
}

/// Steps every live bitmap's animation to `now` (`Bitmap::updateAnimations`):
/// the host walks them, once a frame, before anything is prepared.
fn update_animations(now: f64) -> Result<(), String> {
    let request = bitmap_host::Request {
        op: bitmap_host::op::UPDATE_ALL,
        source: 0,
        rect: [0; 4],
        other: [0; 4],
        values: [0.0; 8],
        now,
        data: ptr::null(),
        length: 0,
        text: ptr::null(),
        result: ptr::null_mut(),
    };
    bitmap_host::request_host(0, &request).map(|_| ())
}

/* ---- the frame --------------------------------------------------------- */

/// The screen's composite (`ScreenScene::composite`): the brightness is asked
/// before the frame opens, the frame is opened before prepareDraw (preparing
/// redraws cached textures the host must see), the animated bitmaps step and
/// the tilemaps prepare, the scene draws, and the dim is a flat quad over the
/// finished picture.
pub(crate) fn composite(record: *mut c_void, runtime: f64) -> Result<(), String> {
    if record.is_null() {
        return Ok(());
    }
    let scene = record.cast::<Scene>();
    // SAFETY: the screen's record is live for the engine's whole run.
    let geometry = unsafe { scene_host::geometry(scene) };
    let (width, height) = (geometry[2], geometry[3]);

    /* The host knows the brightness. Asked before the frame opens: nothing
     * changes the brightness while the scene draws. */
    let dim = graphics_host::run(graphics::SCREEN_DIM, 0, 0, 0, 0, 0, [0.0; 8])?;

    begin_frame(width, height);

    /* Animated bitmaps first, then the tilemaps, which read them: the order
     * SharedState::prepareDraw ran them in. */
    update_animations(runtime)?;
    scene_host::prepare_all()?;

    // SAFETY: the screen's record is live, and so is every member it names.
    unsafe { draw_scene(scene) };

    if dim.values[0] != 0.0 {
        flat([0.0, 0.0, 0.0, dim.values[1] as f32], NORMAL);
    }

    end_frame();
    Ok(())
}

/// What a picture that just reached the surface is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presented {
    /// A frame of the game: the screen's scene was composed and shown.
    Game,
    /// The last picture again, while the engine is blocked (a message box, a
    /// reset): a refresh, not a frame of the game.
    Refresh,
}

/// Notes what just reached the surface. Only a frame of the game hands the
/// screen from the "Starting …" splash to the engine: a refresh presents the
/// last composited picture, which before the first frame is black.
pub(crate) fn note_presented(presented: Presented) {
    // Both kinds own the surface from now on; only a frame of the game also
    // ends the splash (`window.rs`, the two flags).
    crate::window::note_engine_picture();
    if presented == Presented::Game {
        crate::window::note_game_frame();
    }
}

/// The window's swap and the frame count: `GraphicsPrivate::swapGLBuffer`
/// without the engine's forwarding.
pub(crate) fn present(vsync: i32, speed: f64) -> Result<(), String> {
    let applied = graphics_host::run(
        graphics::APPLY_SPEED,
        vsync,
        0,
        0,
        0,
        0,
        speed_values(speed),
    )?;
    if applied.values[0] >= 0.0 {
        render::swap_interval(applied.values[0] as i32);
    }

    graphics_host::run(graphics::DELAY, 0, 0, 0, 0, 0, [0.0; 8])?;

    render::present();
    // A frame of the game is on the surface: the "Starting ..." screen can go.
    note_presented(Presented::Game);
    crate::startup_progress::set(crate::startup_progress::Stage::Running);

    graphics_host::run(graphics::FRAME_DONE, 0, 0, 0, 0, 0, [0.0; 8])?;
    // A host with no surface (the libretro core) takes the finished picture
    // here and decides when this thread goes on: one `retro_run`, one frame.
    crate::frame_sink::publish();
    Ok(())
}

/// The repaint a blocked engine waits on (`Graphics::repaintWait`): the swap
/// and the delay, without a frame of the scene's own.
///
/// Nothing here is a frame of the game. The screen stays whoever's it was: a
/// message box raised during the start-up keeps the "Starting …" splash up (and
/// a game that has drawn already keeps its screen), because the picture this
/// presents is the last composited one — black before the first frame. Counting
/// it as the game's first frame is what handed the screen to an engine that had
/// drawn nothing, and left a black picture with the pad over it.
pub(crate) fn present_only() -> Result<(), String> {
    // Nothing is presented before the engine composed a frame: a refresh of a
    // picture that does not exist is no picture of the engine's, and the
    // window keeps the splash it is drawing (see `render::present`).
    if render::present() {
        note_presented(Presented::Refresh);
    }
    graphics_host::run(graphics::DELAY, 0, 0, 0, 0, 0, [0.0; 8])?;
    // The same for a repaint: a message box's frame is still a picture the
    // pulling host shows (and before the first frame there is none to take).
    crate::frame_sink::publish();
    Ok(())
}

/// `[speed, 0, ...]`: the one value `MKXPZ_GRAPHICS_APPLY_SPEED` reads.
fn speed_values(speed: f64) -> [f64; 8] {
    let mut values = [0.0; 8];
    values[0] = speed;
    values
}

/// `Graphics.update`'s frame: the composite, then the present
/// (`GraphicsPrivate::redrawScreen` without the engine's call between them).
pub(crate) fn redraw(
    record: *mut c_void,
    runtime: f64,
    vsync: i32,
    speed: f64,
) -> Result<(), String> {
    composite(record, runtime)?;
    present(vsync, speed)
}

/// `Graphics.freeze`'s frame: the composite, kept for the transition or fade
/// that follows (`p->screen.composite(); HostRender::keepFrame(...)`).
pub(crate) fn freeze(record: *mut c_void, slot: i32, runtime: f64) -> Result<(), String> {
    composite(record, runtime)?;
    keep_frame(slot);
    Ok(())
}

/// One frame of `Graphics.transition`: the frozen picture, the current one and
/// the transition map at `progress`, drawn into a frame of its own.
pub(crate) fn transition_frame(
    frozen: i32,
    current: i32,
    map: i32,
    progress: f64,
    vague: f64,
    width: i32,
    height: i32,
) {
    begin_frame(width, height);
    if drawing() {
        render::scene::transition(frozen, current, map, progress as f32, vague as f32);
    }
    end_frame();
}

/// One frame of a fade over a frozen picture (`fadeStep`'s frozen branch): the
/// frozen frame, then a flat quad dimming it by `alpha`.
pub(crate) fn fade_frame(slot: i32, alpha: f64, width: i32, height: i32) {
    begin_frame(width, height);
    keep_frame_quad(slot);
    flat([0.0, 0.0, 0.0, alpha as f32], NORMAL);
    end_frame();
}

/* ---- the ABI ----------------------------------------------------------- */

/// Writes a failure into the engine's message buffer, NUL-terminated.
fn write_message(message: *mut c_char, capacity: i32, text: &str) {
    if message.is_null() || capacity <= 0 {
        return;
    }
    let bytes = text.as_bytes();
    let length = bytes.len().min(capacity as usize - 1);
    // SAFETY: the caller passes a writable buffer of `capacity` bytes.
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), message, length);
        message.add(length).write(0);
    }
}

/// Runs one frame call with panics caught and a failure written into the
/// engine's buffer: 0 when it drew, 1 when the engine must raise the message as
/// its `MKXPError`. Every entry below is total in that sense.
fn report(call: impl FnOnce() -> Result<(), String>, message: *mut c_char, capacity: i32) -> i32 {
    match catch_unwind(AssertUnwindSafe(call)) {
        Ok(Ok(())) => 0,
        Ok(Err(error)) => {
            write_message(message, capacity, &error);
            1
        }
        Err(_) => {
            write_message(message, capacity, "The frame host panicked");
            1
        }
    }
}

/// `MkxpzHostFrame` (the old host ABI), in the header's order.
#[repr(C)]
pub struct HostFrame {
    composite: unsafe extern "C" fn(*mut c_void, f64, *mut c_char, i32) -> i32,
    redraw: unsafe extern "C" fn(*mut c_void, f64, i32, f64, *mut c_char, i32) -> i32,
    freeze: unsafe extern "C" fn(*mut c_void, i32, f64, *mut c_char, i32) -> i32,
    transition_frame:
        unsafe extern "C" fn(i32, i32, i32, f64, f64, i32, i32, *mut c_char, i32) -> i32,
    fade_frame: unsafe extern "C" fn(i32, f64, i32, i32, *mut c_char, i32) -> i32,
    present: unsafe extern "C" fn(i32, f64, *mut c_char, i32) -> i32,
    present_only: unsafe extern "C" fn(*mut c_char, i32) -> i32,
}

unsafe extern "C" fn composite_entry(
    screen: *mut c_void,
    runtime: f64,
    message: *mut c_char,
    capacity: i32,
) -> i32 {
    report(|| composite(screen, runtime), message, capacity)
}

unsafe extern "C" fn redraw_entry(
    screen: *mut c_void,
    runtime: f64,
    vsync: i32,
    speed: f64,
    message: *mut c_char,
    capacity: i32,
) -> i32 {
    report(|| redraw(screen, runtime, vsync, speed), message, capacity)
}

unsafe extern "C" fn freeze_entry(
    screen: *mut c_void,
    slot: i32,
    runtime: f64,
    message: *mut c_char,
    capacity: i32,
) -> i32 {
    report(|| freeze(screen, slot, runtime), message, capacity)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn transition_frame_entry(
    frozen: i32,
    current: i32,
    map: i32,
    progress: f64,
    vague: f64,
    width: i32,
    height: i32,
    message: *mut c_char,
    capacity: i32,
) -> i32 {
    report(
        || {
            transition_frame(frozen, current, map, progress, vague, width, height);
            Ok(())
        },
        message,
        capacity,
    )
}

unsafe extern "C" fn fade_frame_entry(
    slot: i32,
    alpha: f64,
    width: i32,
    height: i32,
    message: *mut c_char,
    capacity: i32,
) -> i32 {
    report(
        || {
            fade_frame(slot, alpha, width, height);
            Ok(())
        },
        message,
        capacity,
    )
}

unsafe extern "C" fn present_entry(
    vsync: i32,
    speed: f64,
    message: *mut c_char,
    capacity: i32,
) -> i32 {
    report(|| present(vsync, speed), message, capacity)
}

unsafe extern "C" fn present_only_entry(message: *mut c_char, capacity: i32) -> i32 {
    report(present_only, message, capacity)
}

/// The table handed to the engine (`mkxpz_set_host_frame`).
pub const HOST_FRAME: HostFrame = HostFrame {
    composite: composite_entry,
    redraw: redraw_entry,
    freeze: freeze_entry,
    transition_frame: transition_frame_entry,
    fade_frame: fade_frame_entry,
    present: present_entry,
    present_only: present_only_entry,
};

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    /// `MkxpzHostFrame`'s order is the header's (the old host ABI): a
    /// field added on one side only is visible here instead of shifting every
    /// call after it.
    #[test]
    fn the_frame_table_has_the_headers_layout() {
        let word = size_of::<usize>();
        assert_eq!(size_of::<HostFrame>(), 7 * word);
        assert_eq!(offset_of!(HostFrame, composite), 0);
        assert_eq!(offset_of!(HostFrame, redraw), word);
        assert_eq!(offset_of!(HostFrame, freeze), 2 * word);
        assert_eq!(offset_of!(HostFrame, transition_frame), 3 * word);
        assert_eq!(offset_of!(HostFrame, fade_frame), 4 * word);
        assert_eq!(offset_of!(HostFrame, present), 5 * word);
        assert_eq!(offset_of!(HostFrame, present_only), 6 * word);
    }

    #[test]
    fn a_failure_message_is_truncated_and_terminated() {
        let mut buffer = [1 as c_char; 8];
        write_message(
            buffer.as_mut_ptr(),
            buffer.len() as i32,
            "a bitmap that cannot be static",
        );
        let text: Vec<u8> = buffer
            .iter()
            .take_while(|byte| **byte != 0)
            .map(|byte| *byte as u8)
            .collect();
        assert_eq!(text, b"a bitma");
        assert_eq!(buffer[7], 0, "the buffer's last byte is the terminator");

        // A null or zero-sized buffer is nothing to write into.
        write_message(std::ptr::null_mut(), 8, "ignored");
        write_message(buffer.as_mut_ptr(), 0, "ignored");
    }

    #[test]
    fn a_refresh_never_hands_the_screen_to_the_engine() {
        // A message box (or a reset) repaints the last picture while the engine
        // is blocked, and that picture is black before the first frame. Counting
        // it as the game's first frame is the reported bug: the splash went away
        // and left a black screen with the pad over it.
        crate::window::reset_game_frame();
        note_presented(Presented::Refresh);
        assert!(
            !crate::window::game_frame_seen(),
            "a refresh is not a frame"
        );
        assert!(
            crate::window::engine_picture_seen(),
            "but it is a picture of the engine's, so the window stops drawing"
        );

        note_presented(Presented::Game);
        assert!(
            crate::window::game_frame_seen(),
            "the composed frame is the one that hands the screen over"
        );
        crate::window::reset_game_frame();
    }

    #[test]
    fn the_speed_packet_carries_only_the_multiplier() {
        let values = speed_values(2.0);
        assert_eq!(values[0], 2.0);
        assert_eq!(&values[1..], &[0.0; 7]);
    }
}
