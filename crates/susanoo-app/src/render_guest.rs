//! The renderer as the WASI guest sees it: the same functions as `render.rs`,
//! each one a call into the native host (`susanoo_gpu` imports).
//!
//! The engine logic above this module (bitmaps, scenes, the frame sequencer)
//! is identical in both builds; only the device is across the module
//! boundary. Every pointer passed to an import is an offset in the guest's
//! linear memory with its length next to it; the host copies what it needs
//! during the call and keeps no reference to guest memory.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

pub use susanoo_scene::RenderQuad;
use susanoo_scene::tilemap::AtlasOp;

#[link(wasm_import_module = "susanoo_gpu")]
unsafe extern "C" {
    fn bitmap_create(w: i32, h: i32, pixels: *const u8, len: usize, cpu: i32) -> i32;
    fn bitmap_free(id: i32);
    fn bitmap_size(id: i32, out: *mut i32);
    fn bitmap_texture(id: i32) -> i32;
    fn bitmap_read(id: i32, out: *mut u8, len: usize) -> i32;
    fn bitmap_write(id: i32, pixels: *const u8, len: usize) -> i32;
    fn bitmap_fill(id: i32, rect: *const i32, color: *const f32);
    fn bitmap_gradient(id: i32, rect: *const i32, a: *const f32, b: *const f32, vertical: i32);
    fn bitmap_copy(dst: i32, d: *const f32, src: i32, s: *const f32, smooth: i32);
    fn bitmap_blend(dst: i32, d: *const f32, src: i32, s: *const f32, opacity: f32, smooth: i32);
    fn bitmap_hue(id: i32, hue: f32);
    fn bitmap_blur(id: i32);
    fn bitmap_radial(id: i32, angle: i32, divisions: i32);
    fn max_texture_size() -> i32;
    fn texture_free(id: i32);
    fn atlas(ops: *const u8, len: usize);
    fn frame_begin(w: i32, h: i32);
    fn frame_end();
    fn frame_quad(quad: *const RenderQuad);
    fn frame_push_clip(x: i32, y: i32, w: i32, h: i32);
    fn frame_pop_clip();
    fn frame_begin_target(id: i32, w: i32, h: i32);
    fn frame_end_target();
    fn frame_snapshot();
    fn frame_keep(id: i32);
    fn frame_transition(frozen: i32, current: i32, map: i32, progress: f32, vague: f32);
    fn frame_present() -> i32;
    fn frame_swap_interval(interval: i32) -> i32;
}

/// A texture of the engine's own (an atlas, a window's base) is gone.
pub fn free_texture_id(id: i32) {
    // SAFETY: plain values.
    unsafe { texture_free(id) }
}

/// A setting from the environment the host handed the guest (`SUSANOO_*`).
pub(crate) fn setting(name: &str) -> Option<String> {
    std::env::var(format!("SUSANOO_{}", name.to_uppercase())).ok()
}

/// The host always draws for a guest.
pub fn requested() -> bool {
    true
}

static INSTALLED: AtomicBool = AtomicBool::new(false);

pub(crate) fn install() {
    INSTALLED.store(true, Ordering::SeqCst);
}

pub(crate) fn installed() -> bool {
    INSTALLED.load(Ordering::SeqCst)
}

pub fn max_texture() -> i32 {
    // SAFETY: no arguments.
    unsafe { max_texture_size() }
}

/// The tilemap's atlas work, encoded as `atlas_codec` describes.
pub fn scene_atlas(ops: &[AtlasOp]) {
    let encoded = atlas_codec::encode(ops);
    // SAFETY: the buffer is live for the call.
    unsafe { atlas(encoded.as_ptr(), encoded.len()) }
}

/// Presents the frame the sequencer composed. `true` only when the picture
/// reached the host's display: a host that pulls frames itself (the libretro
/// core, the developer `run_guest` tool) has no platform surface, answers
/// `false`, and takes the picture from its own readback after the step. Either
/// way this side draws nothing itself.
pub fn present() -> bool {
    // SAFETY: no arguments.
    unsafe { frame_present() != 0 }
}

/// The screen as RGBA: the host owns the picture, so the guest has none.
pub fn capture_screen_rgba(_out: &mut Vec<u8>) -> Option<(u32, u32)> {
    None
}

pub(crate) fn swap_interval(interval: i32) -> i32 {
    // SAFETY: a plain value.
    unsafe { frame_swap_interval(interval) }
}

pub(crate) mod bitmap_api {
    use super::*;

    fn rgba_size(w: i32, h: i32) -> Option<usize> {
        if w <= 0 || h <= 0 {
            return None;
        }
        (w as usize).checked_mul(h as usize)?.checked_mul(4)
    }

    pub fn create(w: i32, h: i32, pixels: Option<&[u8]>, cpu: bool) -> i32 {
        let Some(expected) = rgba_size(w, h) else {
            return 0;
        };
        if pixels.is_some_and(|p| p.len() != expected) {
            return 0;
        }
        let (pointer, len) = pixels.map_or((std::ptr::null(), 0), |p| (p.as_ptr(), p.len()));
        // SAFETY: `pointer` names `len` live bytes or is null with 0.
        unsafe { bitmap_create(w, h, pointer, len, cpu as i32) }
    }
    pub fn free(id: i32) {
        // SAFETY: a plain value.
        unsafe { bitmap_free(id) }
    }
    pub fn size(id: i32) -> [i32; 2] {
        let mut out = [0; 2];
        // SAFETY: two writable ints.
        unsafe { bitmap_size(id, out.as_mut_ptr()) };
        out
    }
    pub fn texture(id: i32) -> i32 {
        // SAFETY: a plain value.
        unsafe { bitmap_texture(id) }
    }
    /// The host's CPU pixels cannot be addressed from the guest: callers fall
    /// back to `fill`/`read`/`write`, which every caller already supports.
    pub fn pixels(_id: i32) -> *mut u8 {
        std::ptr::null_mut()
    }
    pub fn read(id: i32) -> Vec<u8> {
        let [w, h] = size(id);
        let Some(len) = rgba_size(w, h) else {
            return Vec::new();
        };
        let mut out = vec![0; len];
        // SAFETY: `out` is writable for its length.
        if unsafe { bitmap_read(id, out.as_mut_ptr(), len) } == 0 {
            out.clear();
        }
        out
    }
    pub fn write(id: i32, p: &[u8]) -> bool {
        let [w, h] = size(id);
        if rgba_size(w, h) != Some(p.len()) {
            return false;
        }
        // SAFETY: `p` is live for the call.
        unsafe { bitmap_write(id, p.as_ptr(), p.len()) != 0 }
    }
    pub fn fill(id: i32, r: [i32; 4], c: [f32; 4]) {
        // SAFETY: both arrays are live for the call.
        unsafe { bitmap_fill(id, r.as_ptr(), c.as_ptr()) }
    }
    pub fn gradient(id: i32, r: [i32; 4], a: [f32; 4], b: [f32; 4], vertical: bool) {
        // SAFETY: as above.
        unsafe { bitmap_gradient(id, r.as_ptr(), a.as_ptr(), b.as_ptr(), vertical as i32) }
    }
    pub fn copy(dst: i32, d: [f32; 4], src: i32, s: [f32; 4], smooth: bool) {
        // SAFETY: as above.
        unsafe { bitmap_copy(dst, d.as_ptr(), src, s.as_ptr(), smooth as i32) }
    }
    pub fn blend(dst: i32, d: [f32; 4], src: i32, s: [f32; 4], opacity: f32, smooth: bool) {
        // SAFETY: as above.
        unsafe { bitmap_blend(dst, d.as_ptr(), src, s.as_ptr(), opacity, smooth as i32) }
    }
    pub fn hue(id: i32, h: f32) {
        // SAFETY: plain values.
        unsafe { bitmap_hue(id, h) }
    }
    pub fn blur(id: i32) {
        // SAFETY: a plain value.
        unsafe { bitmap_blur(id) }
    }
    pub fn radial(id: i32, a: i32, n: i32) {
        // SAFETY: plain values.
        unsafe { bitmap_radial(id, a, n) }
    }
    pub fn keep(id: i32) {
        // SAFETY: a plain value.
        unsafe { frame_keep(id) }
    }
    /// A fresh id for a kept frame. The counter is the guest's, so a save
    /// state carries it and a restored game never reuses a live id.
    pub fn keep_slot() -> i32 {
        static NEXT: AtomicI32 = AtomicI32::new(atlas_codec::FIRST_KEEP);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }
    pub fn limit() -> i32 {
        max_texture()
    }
}

pub(crate) mod scene {
    use susanoo_scene::quad::RenderQuad;

    pub(crate) fn begin(width: i32, height: i32) {
        // SAFETY: plain values.
        unsafe { super::frame_begin(width, height) }
    }
    pub(crate) fn end() {
        // SAFETY: no arguments.
        unsafe { super::frame_end() }
    }
    pub(crate) fn quad(quad: &RenderQuad) {
        // SAFETY: a live `repr(C)` quad for the call.
        unsafe { super::frame_quad(quad) }
    }
    pub(crate) fn push_clip(clip: [i32; 4]) {
        // SAFETY: plain values.
        unsafe { super::frame_push_clip(clip[0], clip[1], clip[2], clip[3]) }
    }
    pub(crate) fn pop_clip() {
        // SAFETY: no arguments.
        unsafe { super::frame_pop_clip() }
    }
    pub(crate) fn begin_target(id: i32, width: i32, height: i32) {
        // SAFETY: plain values.
        unsafe { super::frame_begin_target(id, width, height) }
    }
    pub(crate) fn end_target() {
        // SAFETY: no arguments.
        unsafe { super::frame_end_target() }
    }
    pub(crate) fn snapshot() {
        // SAFETY: no arguments.
        unsafe { super::frame_snapshot() }
    }
    pub(crate) fn keep(id: i32) {
        // SAFETY: a plain value.
        unsafe { super::frame_keep(id) }
    }
    pub(crate) fn transition(frozen: i32, current: i32, map: i32, prog: f32, vague: f32) {
        // SAFETY: plain values.
        unsafe { super::frame_transition(frozen, current, map, prog, vague) }
    }
}

pub use crate::atlas_codec;
