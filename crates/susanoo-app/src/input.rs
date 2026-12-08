//! Susanoo owns the keyboard state the engine reads.
//!
//! Every key source feeds one [`KeyLatch`]: physical keys and the host's pad
//! arrive as events (`engine_jni`) on the engine's event thread. The engine
//! takes a snapshot once per `Input.update` through the host ABI's `keys` hook
//! (on its game thread), so a press shorter than a frame is replayed rather
//! than lost — see `susanoo_core::key_latch`.

use std::ffi::{c_int, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use susanoo_core::key_latch::{KEY_COUNT, KeyLatch, Source};

use crate::controller;
use crate::events::Event;

/// The engine's Escape scancode: Start sends it (`controller::engine_scancode`).
pub const ESCAPE: i32 = 41;

static KEYS: Mutex<Option<KeyLatch>> = Mutex::new(None);

/// Set once the engine has taken its first snapshot (logged once).
static ENGINE_POLLS: AtomicBool = AtomicBool::new(false);

fn with_latch<R>(action: impl FnOnce(&mut KeyLatch) -> R) -> R {
    let mut guard = KEYS.lock().unwrap_or_else(|poison| poison.into_inner());
    action(guard.get_or_insert_with(KeyLatch::new))
}

fn slot(scancode: i32) -> Option<usize> {
    usize::try_from(scancode)
        .ok()
        .filter(|index| *index < KEY_COUNT)
}

/// A key went down (pad or keyboard).
pub fn press(scancode: i32) {
    press_from(Source::KEYBOARD, scancode);
}

/// A key went up (pad or keyboard).
pub fn release(scancode: i32) {
    release_from(Source::KEYBOARD, scancode);
}

/// A key went down from a named source (see [`Source`]).
///
/// One source letting go never lifts a key another source still holds, so a
/// key the pad pressed cannot be released by the physical keyboard, and the
/// other way round.
///
/// A paused game takes no press at all (`crate::pause`): the host's menu owns
/// the screen, and a key that went down under it must not be replayed by the
/// first `Input.update` after the player continues. Releases are still applied,
/// so nothing a source held can stick.
pub fn press_from(source: Source, scancode: i32) {
    if crate::pause::paused() {
        return;
    }
    if let Some(index) = slot(scancode) {
        with_latch(|latch| latch.press_from(source, index));
    }
}

/// A key went up from a named source.
pub fn release_from(source: Source, scancode: i32) {
    if let Some(index) = slot(scancode) {
        with_latch(|latch| latch.release_from(source, index));
    }
}

/// One source lets go of every key it held (a lost focus, a closed menu, a
/// finger lifted from the Extra Keys bar).
pub fn release_source(source: Source) {
    with_latch(|latch| latch.release_source(source));
}

/// Lets go of every key, e.g. when the host's pause opens.
pub fn release_all() {
    with_latch(KeyLatch::release_all);
}

/// Records what an event means for the keyboard. Called for every event the
/// engine sees, before the overlay decides whether to consume it; the event
/// itself is left for the engine.
pub fn observe(event: &Event) {
    match event {
        Event::Key {
            scancode, pressed, ..
        } => {
            if *pressed {
                press_from(Source::KEYBOARD, *scancode);
            } else {
                release_from(Source::KEYBOARD, *scancode);
            }
        }
        Event::PadButton { button, pressed } => {
            if let Some(code) = controller::engine_scancode(*button) {
                if *pressed {
                    press_from(Source::PAD, code);
                } else {
                    release_from(Source::PAD, code);
                }
            }
        }
        Event::Focus(false) | Event::Background(true) => release_all(),
        _ => {}
    }
}

/// The engine's `keys` hook: one snapshot per `Input.update`.
///
/// # Safety
/// `states` must point to `count` writable bytes for the duration of the call.
pub unsafe extern "C" fn keys_hook(_user: *mut c_void, states: *mut u8, count: c_int) -> c_int {
    let Ok(count) = usize::try_from(count) else {
        return 0;
    };
    if states.is_null() || count == 0 {
        return 0;
    }
    // SAFETY: the caller passes `count` writable bytes (see above).
    let out = unsafe { std::slice::from_raw_parts_mut(states, count) };
    out.fill(0);
    if !ENGINE_POLLS.swap(true, Ordering::Relaxed) {
        crate::host::log("input: the engine reads keys from Susanoo");
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_latch(|latch| latch.snapshot(out));
    })) {
        Ok(()) => 1,
        // The engine falls back to its own key state.
        Err(_) => 0,
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// One snapshot of the engine's own key state, exactly as the engine's
    /// `keys` hook would fill it.
    pub(crate) fn snapshot() -> Vec<u8> {
        let mut out = vec![0u8; KEY_COUNT];
        // SAFETY: the hook writes `KEY_COUNT` bytes into the slice.
        unsafe {
            keys_hook(std::ptr::null_mut(), out.as_mut_ptr(), KEY_COUNT as c_int);
        }
        out
    }

    /// The state the game sees after the latch has replayed every change still
    /// queued (a few frames' worth).
    pub(crate) fn settled() -> Vec<u8> {
        let mut out = snapshot();
        for _ in 0..3 {
            out = snapshot();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key the pause tests hold down: D is no RGSS button and a scancode
    /// the latch keeps a slot for.
    const D: u16 = susanoo_input::scancode::D;

    #[test]
    fn a_paused_game_takes_no_press_and_replays_none_after_it() {
        crate::pause::set_host_pause(false);
        release_all();
        let _ = test_support::settled();
        let d = usize::from(D);
        let key = i32::from(D);

        // A key pressed and let go under the pause menu: the game never sees it,
        // in either direction, and nothing is queued for its first frame back.
        crate::pause::set_host_pause(true);
        press_from(Source::PAD, key);
        assert_eq!(test_support::settled()[d], 0, "the press reached the game");

        // A release is still applied (a key a source held must be able to come
        // up), it just has nothing to lift here.
        release_from(Source::PAD, key);
        crate::pause::set_host_pause(false);
        assert_eq!(
            test_support::settled()[d],
            0,
            "the paused press is replayed after the pause"
        );

        // A press the running game makes is seen, as it always was.
        press_from(Source::PAD, key);
        assert_eq!(test_support::settled()[d], 1);
        release_from(Source::PAD, key);
        assert_eq!(test_support::settled()[d], 0);
        release_all();
    }
}
