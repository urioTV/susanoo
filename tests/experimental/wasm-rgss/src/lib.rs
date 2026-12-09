//! Scene records driven by a real Ruby/WASI guest, across a process boundary.
//!
//! `../wasm-scene` proves that the RGSS scene record builds for wasm32 and
//! describes the same quads there as on the host, from a fixed set of cases.
//! This module answers the next question: does the *same* record describe the
//! same quads for frames that a real Ruby guest produced, and does it still do
//! so after that guest has been snapshotted and restored in a fresh process?
//!
//! The boundary here is data, not calls:
//!
//! * the guest (CRuby on WASI, `game/engine_stub.rb` as the facade stand-in)
//!   keeps its sprites behind integer ids and yields, per frame, only the
//!   properties that changed ([`desc`]: a checked, serializable description);
//! * the host validates those ids against its own resource manifest, encodes
//!   the description and hands it *into* this module through linear memory
//!   ([`run_bytes`], `scene_alloc`/`scene_frame`/`scene_out_ptr`);
//! * this module keeps one retained scene record per sprite id, applies the
//!   changed properties and prints the items' exact bits.
//!
//! Nothing here touches a GPU, a device or Android: it is the host side of the
//! boundary, compiled twice (native and wasm32) and compared.

pub mod desc;

use std::cell::RefCell;
use std::fmt::Write as _;

use susanoo_scene::object::{Kind, Object, SCENE_GEOMETRY_BASE};
use susanoo_wasm_scene_probe::host;

pub use desc::{DecodeError, FrameDesc, SpriteDesc};

// One scene record per sprite id, kept across frames: a description carries
// the properties that *changed*, exactly like `Sprite#x=` reaching the facade,
// so the retained record is what makes an after-restore frame identical to
// the control one.
thread_local! {
    static SCENE: RefCell<Vec<(i32, Object)>> = const { RefCell::new(Vec::new()) };
}

/// How many retained scene records there are (a host invariant: it must never
/// exceed the number of ids the guest handed out).
pub fn sprite_count() -> usize {
    SCENE.with(|scene| scene.borrow().len())
}

/// The retained sprite ids, in creation order.
pub fn sprite_ids() -> Vec<i32> {
    SCENE.with(|scene| scene.borrow().iter().map(|(id, _)| *id).collect())
}

/// Decode one description, apply it to the retained records and describe what
/// is drawn.
///
/// A [`SEED`](desc::SEED) description only creates and applies; it returns an
/// empty string. A refused description returns a [`DecodeError`] and leaves the
/// records untouched, so the caller draws nothing for that frame.
pub fn run_bytes(bytes: &[u8]) -> Result<String, DecodeError> {
    let frame = desc::decode(bytes)?;
    Ok(apply(&frame))
}

/// Apply a decoded description to the retained records.
fn apply(frame: &FrameDesc) -> String {
    SCENE.with(|scene| {
        let mut scene = scene.borrow_mut();
        let mut out = String::new();
        for sprite in &frame.sprites {
            let slot = match scene.iter().position(|(id, _)| *id == sprite.id) {
                Some(slot) => slot,
                None => {
                    scene.push((sprite.id, Object::new(Kind::Sprite)));
                    scene.len() - 1
                }
            };
            let object = &mut scene[slot].1;
            object.rgss_version = frame.rgss_version;
            // The description's properties, then the scene geometry: the same
            // order the engine's facade uses (`host::sprite`).
            for (prop, value) in &sprite.props {
                object.set(*prop, *value);
            }
            for (index, value) in frame.geometry.iter().enumerate() {
                object.set(SCENE_GEOMETRY_BASE + index as i32, *value);
            }
            if frame.is_seed() {
                continue;
            }
            let id = sprite.id;
            let items = object.own_items(&sprite.resolved, sprite.face);
            let _ = writeln!(
                out,
                "frame {} sprite {id} items={}",
                frame.frame,
                items.len()
            );
            for (index, item) in items.iter().enumerate() {
                host::format_item(&mut out, index, item);
            }
        }
        if !frame.is_seed() {
            let _ = writeln!(out, "frame {} end sprites={}", frame.frame, scene.len());
        }
        out
    })
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::cell::RefCell;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    // The host writes the description here and reads the items back from here;
    // both pointers are checked against the module's memory on the way in and
    // on the way out (`scene_frame`, and the host's own bounds check).
    thread_local! {
        static IN: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// Status of a refused pointer/length pair (the [`DecodeError`] codes are
    /// 1..=10, `0` is success).
    const OUT_OF_BOUNDS: i32 = 11;
    /// Status of a panic caught at the boundary (wasm32 aborts instead, so the
    /// host sees a trap — never a silently wrong picture).
    const INTERNAL: i32 = 12;

    fn fail(status: i32, message: &str) -> i32 {
        // `try_borrow_mut`: if a panic happened while the buffer was borrowed,
        // the boundary still has to answer with a status instead of panicking
        // a second time.
        OUT.with(|out| {
            if let Ok(mut out) = out.try_borrow_mut() {
                *out = format!("error {status} {message}\n").into_bytes();
            }
        });
        status
    }

    /// Reserve `len` bytes of linear memory for one description and return the
    /// offset. `0` means refused (`len` is 0 or above the format's limit).
    #[unsafe(no_mangle)]
    pub extern "C" fn scene_alloc(len: u32) -> *mut u8 {
        let len = len as usize;
        if len == 0 || len > super::desc::MAX_DESC_BYTES {
            return std::ptr::null_mut();
        }
        IN.with(|input| {
            let mut input = input.borrow_mut();
            input.clear();
            input.resize(len, 0);
            input.as_mut_ptr()
        })
    }

    /// Decode the description at `ptr`/`len`, apply it, and keep the item text
    /// for `scene_out_ptr`/`scene_out_len`. Returns `0` on success.
    #[unsafe(no_mangle)]
    pub extern "C" fn scene_frame(ptr: *const u8, len: u32) -> i32 {
        // Checked crossing: the range has to be inside this module's memory,
        // and the length has to be one the format allows. A host bug then
        // becomes a status word, not a read of somebody else's heap.
        let len = len as usize;
        let start = ptr as usize;
        let pages = core::arch::wasm32::memory_size(0);
        let bytes = pages.saturating_mul(65536);
        if len == 0 || len > super::desc::MAX_DESC_BYTES || start > bytes || len > bytes - start {
            return fail(OUT_OF_BOUNDS, "description range is outside linear memory");
        }
        let status = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: the range was just checked against the module's own
            // memory and the pointer came from `scene_alloc`.
            let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
            match super::run_bytes(slice) {
                Ok(text) => {
                    OUT.with(|out| *out.borrow_mut() = text.into_bytes());
                    0
                }
                Err(error) => fail(error.status(), &error.message()),
            }
        }))
        .unwrap_or_else(|_| fail(INTERNAL, "panic at the scene boundary"));
        status
    }

    /// The item text's offset in linear memory (valid until the next call).
    #[unsafe(no_mangle)]
    pub extern "C" fn scene_out_ptr() -> *const u8 {
        OUT.with(|out| out.borrow().as_ptr())
    }

    /// The item text's length in bytes.
    #[unsafe(no_mangle)]
    pub extern "C" fn scene_out_len() -> usize {
        OUT.with(|out| out.borrow().len())
    }

    /// How many scene records this instance retains.
    #[unsafe(no_mangle)]
    pub extern "C" fn scene_sprite_count() -> i32 {
        super::sprite_count() as i32
    }
}
