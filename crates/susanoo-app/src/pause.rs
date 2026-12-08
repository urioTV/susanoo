//! The host's pause: the game stops at its next frame boundary.
//!
//! The host application (Compose, in the engine's `:engine` process) owns its
//! menus, so it is the one that decides the game should stop while one is up.
//! Nothing would stop by itself: the RGSS thread would keep executing scripts,
//! stepping `Graphics.frame_count` and mixing the soundtrack underneath them.
//! This module is the stop the player asked for, and the JNI call
//! `nativeSetGamePaused` is its one writer.
//!
//! The frame cycle parks the RGSS thread at the boundary it just reached
//! (`graphics_engine::pause_wait`): Ruby executes nothing, the frame count does
//! not move, `Input.update` is not called, and the audio callback writes
//! silence *without advancing the mixer*, so `Audio.bgm_pos` stays where the
//! listener was rather than merely muting.
//!
//! The stop is cooperative and sits on a frame boundary, like the background
//! halt (`sync_host::EngineSync::halt`), but it is not the halt: a halt is tied
//! to the app's lifecycle, is acknowledged by the RGSS thread and is undone by
//! the platform, while the pause belongs to the player and must survive a trip
//! to the home screen. The two nest: a paused game still answers a halt, and
//! the pause is still up when the app comes back.
//!
//! Nothing here takes a lock: the RGSS thread, the event thread, the render
//! thread and the audio callback all read one atomic, and the JNI call is the
//! only writer.

#[cfg(not(test))]
use std::sync::atomic::{AtomicBool, Ordering};

use crate::events::Event;

/// The host's pause: its interface owns the screen.
#[cfg(not(test))]
static HOST: AtomicBool = AtomicBool::new(false);

// Under `cargo test` the flag is per test thread: the tests run in parallel and
// change the same process-wide state a real run has, so a pause one test leaves
// open would park another test's game.
// The initialiser is already `const`; the lint still fires on the Android
// target, so the tests' flag keeps it silenced on their module.
#[cfg(test)]
#[allow(clippy::missing_const_for_thread_local)]
mod flags {
    thread_local! {
        pub(super) static HOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// Parks and resumes announced on this test thread.
        pub(super) static MARKS: std::cell::Cell<(u32, u32)> =
            const { std::cell::Cell::new((0, 0)) };
    }

    /// Counts a park or a resume: the test-side witness of the two lines.
    pub(super) fn marked(parked: bool) {
        MARKS.with(|marks| {
            let (parks, resumes) = marks.get();
            marks.set(if parked {
                (parks + 1, resumes)
            } else {
                (parks, resumes + 1)
            });
        });
    }
}

/// Stores the host's pause; answers the previous one.
fn store_host(open: bool) -> bool {
    #[cfg(not(test))]
    {
        HOST.swap(open, Ordering::SeqCst)
    }
    #[cfg(test)]
    {
        flags::HOST.with(|host| host.replace(open))
    }
}

/// Reads the host's pause.
fn load_host() -> bool {
    #[cfg(not(test))]
    {
        HOST.load(Ordering::SeqCst)
    }
    #[cfg(test)]
    {
        flags::HOST.with(std::cell::Cell::get)
    }
}

/// The host's own pause opened or closed (an interface outside the engine).
/// The game stops at its next frame boundary.
///
/// Called from the JNI thread; answers the previous state. Only the flag
/// changes here: the two log lines a pause has ([`note_parked`],
/// [`note_resumed`]) are the RGSS thread's, at the boundary it really reached.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn set_host_pause(open: bool) -> bool {
    store_host(open)
}

/// The RGSS thread reached a frame boundary with the host's pause up, and
/// stopped there (`graphics_engine::pause_wait`).
///
/// This line is the pause's visible transition — the marker the harnesses wait
/// for (`pause: the host parked the game at its next frame boundary`). It is
/// deliberately not [`set_host_pause`]'s: a request can arrive in the middle of
/// a frame or of a `Graphics.wait` round, and a "parked" line printed then
/// would claim the game had stopped while one more frame was still in flight
/// (a `WAIT`/tick line after the marker, which reads as a frame drawn under the
/// pause when no frame was).
pub(crate) fn note_parked() {
    crate::host::log("pause: the host parked the game at its next frame boundary");
    #[cfg(test)]
    flags::marked(true);
}

/// The RGSS thread left the parked loop: the game runs again.
pub(crate) fn note_resumed() {
    crate::host::log("pause: the host continued the game");
    #[cfg(test)]
    flags::marked(false);
}

/// Whether the host's own pause is up (the tests' own check; the frame cycle
/// reads it through [`paused`]).
#[cfg(test)]
pub(crate) fn host_paused() -> bool {
    load_host()
}

/// The parks and resumes announced on this test thread: `(parks, resumes)`.
#[cfg(test)]
pub(crate) fn marks() -> (u32, u32) {
    flags::MARKS.with(std::cell::Cell::get)
}

/// Whether the game is stopped.
pub(crate) fn paused() -> bool {
    load_host()
}

/// Whether a paused game must not see this event at all.
///
/// The host's menu is modal: a key, a pad button, a finger or a typed character
/// is the menu's while it is up, and the game must not act on it. The RGSS
/// thread is parked, but the engine's own event loop is not, and it would
/// otherwise still buffer typed text, change its pad state or move the mouse
/// over a game nobody is looking at. The events the app's lifecycle needs —
/// background, foreground, focus, a resize, a quit — are deliberately not here.
pub(crate) fn blocks(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { .. }
            | Event::Text(_)
            | Event::PadButton { .. }
            | Event::PadAxis { .. }
            | Event::Touch { .. }
    )
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// Puts the pause back to "running" for a test.
    pub(crate) fn reset() {
        store_host(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_park_marker_is_the_boundary_not_the_hosts_request() {
        let _guard = crate::test_lock::the_shared_state();
        test_support::reset();
        let before = marks();

        // The host asking for a pause changes the flag and nothing else: the
        // marker belongs to the RGSS thread's next boundary, because a request
        // can land in the middle of a frame (or of a Graphics.wait round).
        assert!(!set_host_pause(true), "it was running");
        assert!(paused());
        assert_eq!(marks(), before, "the request alone announced a park");

        // What `graphics_engine::pause_wait` does at the boundary.
        note_parked();
        assert_eq!(marks(), (before.0 + 1, before.1));

        assert!(set_host_pause(false));
        assert!(!paused());
        note_resumed();
        assert_eq!(marks(), (before.0 + 1, before.1 + 1));
        test_support::reset();
    }

    #[test]
    fn the_hosts_own_pause_stops_and_continues_the_game() {
        let _guard = crate::test_lock::the_shared_state();
        test_support::reset();
        assert!(!paused());

        assert!(!set_host_pause(true), "it was running");
        assert!(host_paused());
        assert!(paused(), "the host's pause stops the game");
        assert!(blocks(&Event::Key {
            scancode: 40,
            pressed: true,
            repeat: false,
        }));
        assert!(blocks(&Event::Touch {
            id: 0,
            phase: crate::events::TouchPhase::Down,
            x: 0.5,
            y: 0.5,
        }));
        // Lifecycle events still reach the engine.
        assert!(!blocks(&Event::Background(true)));
        assert!(!blocks(&Event::Focus(false)));
        assert!(!blocks(&Event::Resized {
            width: 100,
            height: 200
        }));
        assert!(!blocks(&Event::Quit));

        assert!(set_host_pause(false));
        assert!(!paused());
        assert!(!set_host_pause(false), "already running");
    }
}
