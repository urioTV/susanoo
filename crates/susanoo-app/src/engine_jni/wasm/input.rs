//! What the host's events mean to a running guest.
//!
//! The JNI entry points do not post anything new for this backend: `nativeKey`,
//! `nativeScancode`, `nativeText`, `nativeTouch`, `nativeBack`, the pad calls,
//! `nativeFocus`, `nativeStop`, `nativePause` and `nativeResume` each translate
//! the platform's input into the engine's own event and queue it
//! (`window::post`/`post_event`) — the queue the native loop reads. This module
//! is the guest's reader of that same queue: [`window::application_event`]
//! turns a queued event back into the engine's `Event`, and [`action`] says what
//! the loop does with it. Stop, pause and resume therefore work with no change
//! to the JNI session, and keyboard and pad keys reach the game.
//!
//! # What the guest takes today
//!
//! A key, and only a key: `wasm_host::Game::key` (`susanoo_guest_key`) is the
//! guest's one ingress. Its repeat flag and the engine's modifier mask are
//! dropped with it, so a guest has no Alt+Enter, no F12 and no typed character.
//!
//! Everything else is [`Action::Deferred`]: it is counted and logged once per
//! kind, never guessed at. The remaining integration is exactly this:
//!
//! 1. `crates/susanoo-guest/build-guest.sh` lists the module's exports
//!    explicitly: `susanoo_guest_event_v1` must be added to it.
//! 2. `crates/susanoo-app/src/wasm_host/mod.rs` must resolve the export in
//!    `Game::boot` (`get_typed_func::<(u32, u32), i32>("susanoo_guest_event_v1")`)
//!    and expose it as one method that copies the message into the guest and
//!    calls it — the event change's own API, beside `Game::key`.
//! 3. [`deliver`]'s deferred arm then encodes the event with the versioned
//!    codec (`crate::events::codec::encode`, version 1) and calls that method;
//!    [`Action::Deferred`] and [`Deferred`] disappear.
//!
//! Nothing in this module posts to the guest's queue by hand: the guest's
//! window state is its own, and a native event only ever reaches it through an
//! export.

use crate::events::Event;
use crate::window::{self, MkxpzEvent};

/// The engine's key latch has one slot per scancode (`susanoo-core`'s
/// `key_latch::KEY_COUNT`): scancode 0 is "no key" and anything past the last
/// slot has nowhere to go, so the host refuses both before the guest sees them.
const KEY_COUNT: i32 = susanoo_core::key_latch::KEY_COUNT as i32;

/// One thing the loop must do with an event the host queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// Nothing for the guest: a wake-up, or an event it could not translate.
    Nothing,
    /// The game is over: the host asked it to stop (`EngineBridge.nativeStop`).
    Quit,
    /// The app went into (`true`) or came back from (`false`) the background.
    /// The loop parks the guest; it is not an event the guest takes.
    Halt(bool),
    /// One key edge, which the guest takes today.
    Key { scancode: i32, pressed: bool },
    /// A real event the guest's one ingress cannot carry yet.
    Deferred(Kind),
}

/// The kinds of event [`Action::Deferred`] reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Touch,
    Pad,
    Back,
    Focus,
    Resized,
}

impl Kind {
    fn describe(self) -> &'static str {
        match self {
            Self::Text => "a text event (the soft keyboard)",
            Self::Touch => "a touch",
            Self::Pad => "a pad event (buttons, axes, a device appearing)",
            Self::Back => "the Back event",
            Self::Focus => "a focus change",
            Self::Resized => "a resize",
        }
    }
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
            Some(Event::Key {
                scancode, pressed, ..
            }) => key(scancode, pressed),
            Some(Event::Text(_)) => Action::Deferred(Kind::Text),
            Some(Event::Touch { .. }) => Action::Deferred(Kind::Touch),
            Some(Event::Focus(_)) => Action::Deferred(Kind::Focus),
            Some(Event::Resized { .. }) => Action::Deferred(Kind::Resized),
            Some(
                Event::PadButton { .. }
                | Event::PadAxis { .. }
                | Event::PadAdded { .. }
                | Event::PadRemoved,
            ) => Action::Deferred(Kind::Pad),
            Some(Event::Back) => Action::Deferred(Kind::Back),
        },
    }
}

/// A key edge the guest's key latch has a slot for.
fn key(scancode: i32, pressed: bool) -> Action {
    if !(1..KEY_COUNT).contains(&scancode) {
        return Action::Nothing;
    }
    Action::Key { scancode, pressed }
}

/// The events the guest could not take, counted, with one log line per kind: a
/// standing gap must say so once, not once per finger.
#[derive(Default)]
pub(super) struct Deferred {
    kinds: Vec<Kind>,
    events: u64,
}

impl Deferred {
    /// Counts one event and says once what it waits for.
    pub(super) fn note(&mut self, kind: Kind) {
        self.events += 1;
        if self.kinds.contains(&kind) {
            return;
        }
        self.kinds.push(kind);
        crate::host::log(&format!(
            "wasm: {} waits for the guest's event ingress (see engine_jni/wasm/input.rs)",
            kind.describe()
        ));
    }

    /// How many events the guest did not take.
    pub(super) fn events(&self) -> u64 {
        self.events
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

    #[test]
    fn a_key_is_the_one_event_the_guest_takes() {
        assert_eq!(
            action(&queued(&Event::Key {
                scancode: 4,
                pressed: true,
                repeat: false,
            })),
            Action::Key {
                scancode: 4,
                pressed: true
            }
        );
        // A repeat is a press the guest's key latch already understands; its
        // own repeat flag has no ingress yet (see the module docs).
        assert_eq!(
            action(&queued(&Event::Key {
                scancode: 4,
                pressed: true,
                repeat: true,
            })),
            Action::Key {
                scancode: 4,
                pressed: true
            }
        );
        assert_eq!(
            action(&queued(&Event::Key {
                scancode: 4,
                pressed: false,
                repeat: false,
            })),
            Action::Key {
                scancode: 4,
                pressed: false
            }
        );
    }

    #[test]
    fn a_key_with_no_slot_in_the_latch_is_not_guessed_at() {
        for scancode in [0, -1, KEY_COUNT, KEY_COUNT + 1, i32::MAX] {
            assert_eq!(
                action(&queued(&Event::Key {
                    scancode,
                    pressed: true,
                    repeat: false,
                })),
                Action::Nothing,
                "scancode {scancode}"
            );
        }
        assert_eq!(
            action(&queued(&Event::Key {
                scancode: KEY_COUNT - 1,
                pressed: true,
                repeat: false,
            })),
            Action::Key {
                scancode: KEY_COUNT - 1,
                pressed: true
            },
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
    fn everything_the_guest_cannot_take_yet_is_named() {
        let cases = [
            (Event::Text("Fio".to_string()), Kind::Text),
            (
                Event::Touch {
                    id: 1,
                    phase: TouchPhase::Down,
                    x: 0.5,
                    y: 0.5,
                },
                Kind::Touch,
            ),
            (
                Event::PadButton {
                    button: 0,
                    pressed: true,
                },
                Kind::Pad,
            ),
            (Event::PadAxis { axis: 0, value: 12 }, Kind::Pad),
            (Event::Focus(true), Kind::Focus),
            (
                Event::Resized {
                    width: 1080,
                    height: 2400,
                },
                Kind::Resized,
            ),
            (Event::Back, Kind::Back),
        ];
        for (event, kind) in cases {
            assert_eq!(action(&queued(&event)), Action::Deferred(kind), "{event:?}");
        }
    }

    #[test]
    fn a_wake_up_is_not_an_event() {
        assert_eq!(action(&MkxpzEvent::with(window::NONE)), Action::Nothing);
    }

    #[test]
    fn each_kind_is_reported_once_and_all_of_them_are_counted() {
        let _guard = crate::test_lock::the_shared_state();
        let mut deferred = Deferred::default();
        deferred.note(Kind::Touch);
        deferred.note(Kind::Touch);
        deferred.note(Kind::Pad);
        assert_eq!(deferred.kinds, vec![Kind::Touch, Kind::Pad]);
        assert_eq!(deferred.events(), 3);
    }
}
