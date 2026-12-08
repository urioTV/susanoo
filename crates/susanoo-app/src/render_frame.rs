//! The frame bookkeeping of the engine's draw path, owned by the host.
//!
//! `runtime/mkxp-z/src/display/host-render.cpp` used to keep four pieces of
//! state in C++: whether a frame is open, the size of the frame last begun,
//! and the next texture id to hand a bitmap. They move here, behind
//! `MkxpzHostRenderFrame` (the old host ABI). The host's drawing
//! (`render.rs`) is unchanged: this module only answers the engine's questions
//! about the frame it is in.
//!
//! Two rules are kept from the C++, because the drawing depends on them:
//!
//! - the size survives the end of a frame: a quad built after `endFrame`
//!   still sizes its screen quad by the last frame's size;
//! - ids start at 1 and 0 is never handed out, since 0 means "no texture" to
//!   the host and the engine's `freeTexture` ignores it.

use std::ffi::{c_int, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::sync::Mutex;

/// The frame state: open or not, its size, and the next texture id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    in_frame: bool,
    width: i32,
    height: i32,
    next_texture: i32,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            in_frame: false,
            width: 0,
            height: 0,
            next_texture: 1,
        }
    }
}

impl Frame {
    /// Opens a frame of `width` x `height`. Beginning while one is open
    /// replaces its size, as the C++ did.
    pub fn begin(&mut self, width: i32, height: i32) {
        self.in_frame = true;
        self.width = width;
        self.height = height;
    }

    /// Closes the open frame. Returns whether one was open: the host's
    /// `endFrame` is called only then.
    pub fn end(&mut self) -> bool {
        std::mem::replace(&mut self.in_frame, false)
    }

    pub fn in_frame(&self) -> bool {
        self.in_frame
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    /// A fresh texture id. Ids run 1, 2, 3, and never 0. The counter wraps
    /// at `i32::MAX` back to 1 instead of overflowing.
    pub fn new_texture_id(&mut self) -> i32 {
        let id = self.next_texture;
        self.next_texture = if id == i32::MAX { 1 } else { id + 1 };
        id
    }
}

static FRAME: Mutex<Frame> = Mutex::new(Frame {
    in_frame: false,
    width: 0,
    height: 0,
    next_texture: 1,
});

/// A fresh texture id for one of the engine's own offscreen targets — a
/// window's base, a tilemap's atlas — the same counter the engine's
/// `HostRender::newTextureId` reads (`frameState()`'s), 0 when the frame state
/// is not there (it never is not, in a hosted engine).
pub fn next_texture_id() -> i32 {
    with_frame(0, |frame| frame.new_texture_id())
}

/* The frame sequencer's side (`frame_host.rs`): the table's entries without
 * the host's user pointer. `HostRender::beginFrame` opened the renderer's frame
 * first and this one second, and `endFrame` closed this one first; the
 * sequencer keeps that order. */

/// Opens (or resizes) the bookkeeping of a frame.
pub(crate) fn begin(width: i32, height: i32) {
    with_frame((), |frame| frame.begin(width, height));
}

/// Closes the frame; whether one was open.
pub(crate) fn end() -> bool {
    with_frame(false, |frame| frame.end())
}

/// Whether a frame is open.
pub(crate) fn is_open() -> bool {
    with_frame(false, |frame| frame.in_frame())
}

/// The size of the frame last begun; it survives the end of the frame.
pub(crate) fn size() -> (i32, i32) {
    with_frame((0, 0), |frame| (frame.width(), frame.height()))
}

fn with_frame<T>(fallback: T, f: impl FnOnce(&mut Frame) -> T) -> T {
    panic::catch_unwind(AssertUnwindSafe(|| {
        let mut frame = FRAME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut frame)
    }))
    .unwrap_or(fallback)
}

/// `MkxpzHostRenderFrame` from the old host ABI, in order.
#[repr(C)]
pub struct HostRenderFrame {
    pub begin_frame: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    pub end_frame: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub in_frame: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub width: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub height: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub new_texture_id: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub user: *mut c_void,
}

unsafe extern "C" fn begin_frame(_user: *mut c_void, width: c_int, height: c_int) {
    with_frame((), |frame| frame.begin(width, height));
}

unsafe extern "C" fn end_frame(_user: *mut c_void) -> c_int {
    with_frame(0, |frame| c_int::from(frame.end()))
}

unsafe extern "C" fn in_frame(_user: *mut c_void) -> c_int {
    with_frame(0, |frame| c_int::from(frame.in_frame()))
}

unsafe extern "C" fn width(_user: *mut c_void) -> c_int {
    with_frame(0, |frame| frame.width())
}

unsafe extern "C" fn height(_user: *mut c_void) -> c_int {
    with_frame(0, |frame| frame.height())
}

unsafe extern "C" fn new_texture_id(_user: *mut c_void) -> c_int {
    with_frame(0, |frame| frame.new_texture_id())
}

/// The table the engine is given (`mkxpz_set_host_render_frame`).
pub const HOST_RENDER_FRAME: HostRenderFrame = HostRenderFrame {
    begin_frame,
    end_frame,
    in_frame,
    width,
    height,
    new_texture_id,
    user: std::ptr::null_mut(),
};

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    /// The table tests share the one process-wide frame; they take turns.
    static TURN: Mutex<()> = Mutex::new(());

    fn reset() {
        *FRAME.lock().unwrap() = Frame::default();
    }

    #[test]
    fn defaults_are_no_frame_zero_size_and_texture_one() {
        let frame = Frame::default();
        assert!(!frame.in_frame());
        assert_eq!((frame.width(), frame.height()), (0, 0));
        let mut frame = frame;
        assert_eq!(frame.new_texture_id(), 1);
    }

    #[test]
    fn begin_opens_and_records_the_size() {
        let mut frame = Frame::default();
        frame.begin(640, 480);
        assert!(frame.in_frame());
        assert_eq!((frame.width(), frame.height()), (640, 480));
    }

    #[test]
    fn end_reports_whether_a_frame_was_open_once() {
        let mut frame = Frame::default();
        assert!(!frame.end(), "ending with no frame open reports nothing");
        frame.begin(320, 240);
        assert!(frame.end());
        assert!(!frame.end(), "a second end finds no frame open");
        assert!(!frame.in_frame());
    }

    #[test]
    fn the_size_survives_the_end_of_the_frame() {
        let mut frame = Frame::default();
        frame.begin(544, 416);
        frame.end();
        assert_eq!((frame.width(), frame.height()), (544, 416));
    }

    #[test]
    fn beginning_again_replaces_the_size_and_stays_open() {
        let mut frame = Frame::default();
        frame.begin(640, 480);
        frame.begin(800, 600);
        assert!(frame.in_frame());
        assert_eq!((frame.width(), frame.height()), (800, 600));
        assert!(frame.end());
        assert!(!frame.end());
    }

    #[test]
    fn texture_ids_run_up_from_one_and_never_hand_out_zero() {
        let mut frame = Frame::default();
        let ids: Vec<i32> = (0..1000).map(|_| frame.new_texture_id()).collect();
        assert_eq!(ids.first(), Some(&1));
        assert_eq!(ids.last(), Some(&1000));
        assert!(ids.iter().all(|&id| id > 0));
        assert!(ids.windows(2).all(|pair| pair[1] == pair[0] + 1));
    }

    #[test]
    fn texture_ids_wrap_past_the_maximum_without_zero() {
        let mut frame = Frame {
            next_texture: i32::MAX,
            ..Frame::default()
        };
        assert_eq!(frame.new_texture_id(), i32::MAX);
        assert_eq!(frame.new_texture_id(), 1);
    }

    #[test]
    fn the_table_answers_like_the_state_it_wraps() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        reset();
        let table = &HOST_RENDER_FRAME;
        let user = table.user;
        unsafe {
            assert_eq!((table.in_frame)(user), 0);
            assert_eq!((table.end_frame)(user), 0);
            (table.begin_frame)(user, 640, 480);
            assert_eq!((table.in_frame)(user), 1);
            assert_eq!((table.width)(user), 640);
            assert_eq!((table.height)(user), 480);
            assert_eq!((table.new_texture_id)(user), 1);
            assert_eq!((table.new_texture_id)(user), 2);
            assert_eq!((table.end_frame)(user), 1);
            assert_eq!((table.in_frame)(user), 0);
            assert_eq!((table.width)(user), 640);
        }
        reset();
    }

    #[test]
    fn the_table_is_the_size_the_abi_expects() {
        // Seven pointer-sized fields: six functions and the user pointer.
        assert_eq!(
            std::mem::size_of::<HostRenderFrame>(),
            7 * std::mem::size_of::<*const ()>()
        );
    }
}
