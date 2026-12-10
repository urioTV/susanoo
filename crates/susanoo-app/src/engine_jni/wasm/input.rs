//! What the host's events mean to a running guest.
//!
//! The JNI entry points do not post anything new for this backend: `nativeKey`,
//! `nativeScancode`, `nativeText`, `nativeTouch`, `nativeBack`, the pad calls,
//! `nativeFocus`, `nativeStop`, `nativePause` and `nativeResume` each translate
//! the platform's input into the engine's own event and queue it
//! (`window::post`/`post_event`) — the queue the native loop reads. This module
//! is the guest's reader of that same queue: [`window::application_event`]
//! turns a queued event back into the engine's `Event`, and [`action`] says what
//! the loop does with it.
//!
//! # What the guest takes
//!
//! * a key, a text, a touch, a pad button or axis, a pad appearing or leaving,
//!   Back, focus, a resize: one event, through the guest's versioned event
//!   ingress (`Game::event` → `susanoo_guest_event_v1`). A key keeps what only
//!   the platform knows: its repeat flag and the engine's modifier mask
//!   (`MkxpzEvent::c`), which the native path hands the engine the same way.
//! * a key on a guest module built before that export existed: `Game::key`
//!   (`susanoo_guest_key`), the older, key-only ingress.
//!
//! # What the loop takes for itself
//!
//! Stop, the app's background and the app's return are not the guest's events
//! here: [`Action::Quit`] ends the run and [`Action::Halt`] parks the loop, so
//! no script runs and the frame clock is not the game's. The guest would refuse
//! a `Background(true)` anyway (its engine's halt would wait on the very thread
//! that has to acknowledge it), so the host's own lifecycle decision is where
//! it belongs.

use crate::events::Event;
use crate::window::{self, MkxpzEvent};

/// The engine's key latch has one slot per scancode (`susanoo-core`'s
/// `key_latch::KEY_COUNT`): scancode 0 is "no key" and anything past the last
/// slot has nowhere to go, so the host refuses both before the guest sees them.
const KEY_COUNT: i32 = susanoo_core::key_latch::KEY_COUNT as i32;

/// One thing the loop must do with an event the host queued.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// Nothing for the guest: a wake-up, or an event it could not translate.
    Nothing,
    /// The game is over: the host asked it to stop (`EngineBridge.nativeStop`).
    Quit,
    /// The app went into (`true`) or came back from (`false`) the background.
    /// The loop parks the guest; it is not an event the guest takes.
    Halt(bool),
    /// One native event for the guest, with the modifier mask the platform
    /// sent (nonzero for a key only).
    Deliver(Event, u32),
}

/// What the loop does with one queued event.
pub(super) fn action(event: &MkxpzEvent) -> Action {
    match event.kind {
        window::QUIT | window::APP_TERMINATING => Action::Quit,
        window::APP_WILL_ENTER_BACKGROUND => Action::Halt(true),
        window::APP_DID_ENTER_FOREGROUND => Action::Halt(false),
        _ => match window::application_event(event) {
            None => Action::Nothing,
            Some(Event::Quit) => Action::Quit,
            Some(Event::Background(into)) => Action::Halt(into),
            Some(key @ Event::Key { scancode, .. }) => {
                // A key the latch has no slot for is dropped here: the codec
                // would refuse it anyway, and a key nobody can play must not
                // become an error line.
                if !(1..KEY_COUNT).contains(&scancode) {
                    return Action::Nothing;
                }
                // `c` is the engine's `MKXPZ_MOD_*` mask (`engine_jni::post_key`
                // put it there); the events without a key carry none.
                Action::Deliver(key, event.c.max(0) as u32)
            }
            Some(other) => Action::Deliver(other, 0),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::TouchPhase;

    /// One event through the queue the JNI helpers really use: the translation
    /// is part of what this module reads, so the test takes the same path.
    fn queued(event: &Event) -> MkxpzEvent {
        let _guard = crate::test_lock::the_shared_state();
        window::clear_events();
        window::post_event(event);
        window::wait_event(0).expect("the event was queued")
    }

    /// A key as `engine_jni::post_key` queues it, with its modifiers.
    fn key(scancode: i32, pressed: bool, repeat: bool, modifiers: i32) -> MkxpzEvent {
        let mut event = MkxpzEvent::with(if pressed {
            window::KEY_DOWN
        } else {
            window::KEY_UP
        });
        event.a = scancode;
        event.c = modifiers;
        event.d = i32::from(repeat);
        event
    }

    #[test]
    fn a_key_carries_its_repeat_and_modifiers_to_the_guest() {
        assert_eq!(
            action(&key(4, true, false, 0)),
            Action::Deliver(
                Event::Key {
                    scancode: 4,
                    pressed: true,
                    repeat: false
                },
                0
            )
        );
        // The native path's Alt+Enter: the modifier mask travels separately.
        let modifiers = (window::MOD_LSHIFT | window::MOD_LALT) as u32;
        assert_eq!(
            action(&key(4, true, true, modifiers as i32)),
            Action::Deliver(
                Event::Key {
                    scancode: 4,
                    pressed: true,
                    repeat: true
                },
                modifiers
            )
        );
        assert_eq!(
            action(&key(4, false, false, 0)),
            Action::Deliver(
                Event::Key {
                    scancode: 4,
                    pressed: false,
                    repeat: false
                },
                0
            )
        );
    }

    #[test]
    fn a_key_with_no_slot_in_the_latch_is_not_guessed_at() {
        for scancode in [0, -1, KEY_COUNT, KEY_COUNT + 1, i32::MAX] {
            assert_eq!(action(&key(scancode, true, false, 0)), Action::Nothing);
        }
        assert_eq!(
            action(&key(KEY_COUNT - 1, true, false, 0)),
            Action::Deliver(
                Event::Key {
                    scancode: KEY_COUNT - 1,
                    pressed: true,
                    repeat: false
                },
                0
            ),
            "the last slot is a real one"
        );
    }

    #[test]
    fn the_hosts_stop_and_lifecycle_park_the_guest() {
        assert_eq!(action(&MkxpzEvent::with(window::QUIT)), Action::Quit);
        assert_eq!(
            action(&MkxpzEvent::with(window::APP_TERMINATING)),
            Action::Quit
        );
        assert_eq!(
            action(&MkxpzEvent::with(window::APP_WILL_ENTER_BACKGROUND)),
            Action::Halt(true)
        );
        assert_eq!(
            action(&MkxpzEvent::with(window::APP_DID_ENTER_FOREGROUND)),
            Action::Halt(false)
        );
        // The same two events as the JNI calls post them (`pause_session`).
        assert_eq!(
            action(&queued(&Event::Background(true))),
            Action::Halt(true)
        );
        assert_eq!(
            action(&queued(&Event::Background(false))),
            Action::Halt(false)
        );
        assert_eq!(action(&queued(&Event::Quit)), Action::Quit);
    }

    #[test]
    fn every_other_native_event_reaches_the_guest() {
        let cases = [
            (Event::Text("Fio".to_string()), 0),
            (
                Event::Touch {
                    id: 1,
                    phase: TouchPhase::Down,
                    x: 0.5,
                    y: 0.5,
                },
                0,
            ),
            (
                Event::PadButton {
                    button: 0,
                    pressed: true,
                },
                0,
            ),
            (Event::PadAxis { axis: 0, value: 12 }, 0),
            (Event::Focus(true), 0),
            (
                Event::Resized {
                    width: 1080,
                    height: 2400,
                },
                0,
            ),
            (Event::Back, 0),
        ];
        for (event, modifiers) in cases {
            assert_eq!(
                action(&queued(&event)),
                Action::Deliver(event.clone(), modifiers),
                "{event:?}"
            );
        }
    }

    #[test]
    fn a_wake_up_is_not_an_event() {
        assert_eq!(action(&MkxpzEvent::with(window::NONE)), Action::Nothing);
    }
}
