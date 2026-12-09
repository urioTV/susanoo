//! A host that pulls the engine's frames itself.
//!
//! The window host presents each finished frame into its own surface
//! (`render::present`). A host with no surface — the libretro core
//! (`crates/susanoo-libretro`) — installs a sink instead: every picture the
//! engine presents is read back from the game screen's target
//! (`render::capture_screen_rgba`) and handed to the sink, which decides when
//! the engine's frame thread may go on. That is how one `retro_run` becomes
//! exactly one frame of the game, with the frontend's own pacing.
//!
//! The sink runs on the engine's render thread, inside the frame the engine was
//! presenting, with no engine lock held beyond the frame cycle's own. It must
//! not call back into the engine: a Ruby exception is a `longjmp`, and a Rust
//! frame in between is undefined behaviour (`docs/rust-engine.md`, rule 5).

use std::sync::{Mutex, OnceLock};

/// What a presented picture is handed to: its size and RGBA rows, top first.
///
/// Called on the engine's render thread once per presented frame. A sink that
/// wants the engine to wait for something (the libretro core waits for the
/// frontend's next `retro_run`) blocks here; that only delays the game's own
/// thread, never the host's caller.
pub type Sink = Box<dyn Fn(u32, u32, &[u8]) + Send + Sync>;

static SINK: OnceLock<Mutex<Option<Sink>>> = OnceLock::new();

/// The sink's slot. Poisoning is recovered: a panicking sink must not turn the
/// engine's next frame into a second failure.
fn slot() -> std::sync::MutexGuard<'static, Option<Sink>> {
    SINK.get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// Installs the sink (`Some`) or removes it (`None`). Called before the game
/// starts, or while no frame is being presented.
pub fn set(sink: Option<Sink>) {
    *slot() = sink;
}

/// Whether a sink is installed: the cheap test the frame cycle makes first.
pub fn installed() -> bool {
    SINK.get().is_some_and(|slot| {
        slot.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_some()
    })
}

/// Hands the picture the engine just presented to the sink, if there is one.
///
/// Called at the end of a present (`frame_host.rs`), on the render thread. The
/// pixels are the game screen, not the window: the same picture the host's
/// surface would have carried.
pub(crate) fn publish() {
    // The WASI guest has no picture of its own (the host drew it): the
    // finished frame is where the game hands control back to its host.
    #[cfg(target_os = "wasi")]
    crate::guest::frame_boundary();
    #[cfg(not(target_os = "wasi"))]
    publish_to_sink();
}

#[cfg(not(target_os = "wasi"))]
fn publish_to_sink() {
    let Some(shared) = SINK.get() else {
        return;
    };
    // Cheap check first, then the readback: a run that presents without a sink
    // (the Android host) never pays for it.
    if shared
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .is_none()
    {
        return;
    }
    let mut rgba = Vec::new();
    let started = std::time::Instant::now();
    let Some((width, height)) = crate::render::capture_screen_rgba(&mut rgba) else {
        return;
    };
    // `SUSANOO_FRAME_TIMING=1` (or `debug.susanoo.frame_timing` on Android):
    // what the readback costs, per frame. Off by default.
    if crate::render::setting("frame_timing").is_some() {
        crate::host::log(&format!(
            "frame: readback of {width}x{height} took {:?}",
            started.elapsed()
        ));
    }
    let sink = slot();
    if let Some(sink) = sink.as_ref() {
        sink(width, height, &rgba);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The slot is process-wide, so this is one test: it installs a sink,
    /// checks that the cheap test and `publish` see it, then removes it.
    #[test]
    fn a_sink_is_optional_and_only_runs_when_installed() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        set(None);
        assert!(!installed());
        set(Some(Box::new(move |_w, _h, _pixels| {
            seen.fetch_add(1, Ordering::SeqCst);
        })));
        assert!(installed());
        // No frame was presented in this process: the readback answers nothing
        // and the sink is not called (there is no picture).
        publish();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        set(None);
        assert!(!installed());
    }
}
