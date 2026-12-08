//! The physical pad on Android: which device a key came from, what it means,
//! and the per-device state that keeps one press from counting twice.
//!
//! The host application receives a gamepad's buttons and its stick from
//! Android and hands them to the engine ([`crate::engine_jni`]: `nativePadButton`
//! and `nativePadAxis`, with the platform's device id and key code). This
//! module is the engine's side of that: it answers what the engine has to see.
//!
//! * **Which engine button is it?** [`android_button`] maps Android's key code
//!   to the engine's numbering (`susanoo_input::codes::pad`), the same numbers
//!   mkxp-z's bindings store.
//! * **Has anything already reported this press?** The platform reports one
//!   press more than once: Android repeats a held key, and a pad whose driver
//!   sends both the D-pad's keys and a hat axis announces one direction twice.
//!   Each device keeps the set of buttons it holds ([`Pads::button`]): the
//!   first holder produces the press and the last release produces the release,
//!   so the game sees one press and one release per physical press, whichever
//!   channels reported it. Only the *first* holder claims a real use; a repeat
//!   is the same press, not a new one.
//! * **Is this device a pad?** Its own input proves it: a key no keyboard has
//!   (`BUTTON_A`, `BUTTON_START`, …), and a stick position, which only a pad
//!   sends ([`learn`]). A device that arrives through the platform's input
//!   device listener is filtered by [`mask_is_pad`] before it is reported.
//!
//! Nothing here reads the clock, draws or knows about a screen: the rules are
//! unit-tested without a device.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use crate::controller::{AXIS_LEFT_X, AXIS_LEFT_Y, STICK_DEADZONE};
use crate::events::Event;
use susanoo_input::codes::pad::BUTTON_COUNT;
use susanoo_input::codes::pad::button::*;

/// A pad button is in the engine's numbering, which has room for this many.
fn is_engine_button(index: u8) -> bool {
    usize::from(index) < BUTTON_COUNT
}

/// Everything one device holds right now.
#[derive(Debug, Clone, Default)]
struct Device {
    /// Buttons this device holds. A set, not an edge log: the platform repeats
    /// a held key, and a pad's driver can report one press twice, so a press
    /// that is already down and a release that is already up change nothing —
    /// they cannot double-count a press nor leave a button stuck.
    buttons: BTreeSet<u8>,
    /// The two stick axes, as the last motion left them.
    stick: (i16, i16),
    /// The stick has been past the deadzone since it last came back: a push
    /// counts once, not once per motion event.
    pushed: bool,
}

/// What changed, beyond the events themselves.
///
/// `real` answers "did the player just use the pad?": a press on a button the
/// game knows, or a stick that went past its deadzone — never a device being
/// plugged in, never an unmapped button, never an axis still inside the
/// deadzone.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Changes {
    pub events: Vec<Event>,
    pub real: bool,
}

impl Changes {
    fn none() -> Self {
        Self::default()
    }

    fn real() -> Self {
        Self {
            events: Vec::new(),
            real: true,
        }
    }

    fn push(mut self, event: Event) -> Self {
        self.events.push(event);
        self
    }
}

/// Combines two changes: both events, and "real" when either was.
fn merge(mut into: Changes, other: Changes) -> Changes {
    into.events.extend(other.events);
    into.real |= other.real;
    into
}

/// Every pad the source knows about, keyed by
/// [`device_key`].
#[derive(Debug, Default, Clone)]
pub struct Pads {
    devices: BTreeMap<u64, Device>,
    /// The pads the platform reported, by Android device id, with their names:
    /// what the launcher shows and what a disconnect is recognised by.
    known: BTreeMap<i32, String>,
}

impl Pads {
    pub const EMPTY: Self = Self {
        devices: BTreeMap::new(),
        known: BTreeMap::new(),
    };

    /// The platform's input device listener says a pad exists. Answers the
    /// event for the launcher, if this is news.
    pub fn device_added(&mut self, id: i32, name: &str) -> Changes {
        let fresh = self.known.insert(id, name.to_string()).is_none();
        if !fresh {
            return Changes::none();
        }
        Changes::none().push(Event::PadAdded {
            name: name.to_string(),
        })
    }

    /// A pad went away: everything the source held is let go (the events carry
    /// no device id, so the release is for all of them) and the launcher is
    /// told once the last pad is gone.
    pub fn device_removed(&mut self, id: i32) -> Changes {
        if self.known.remove(&id).is_none() {
            return Changes::none();
        }
        let mut changes = self.release_all();
        if self.known.is_empty() {
            changes = changes.push(Event::PadRemoved);
        }
        changes
    }

    /// Whether any pad is connected (the platform said so).
    pub fn connected(&self) -> bool {
        !self.known.is_empty()
    }

    /// The name of the first pad, for the launcher's indicator.
    pub fn name(&self) -> Option<&str> {
        self.known.values().next().map(String::as_str)
    }

    /// Whether the platform's device listener reported this device.
    pub fn knows(&self, id: i32) -> bool {
        self.known.contains_key(&id)
    }

    /// Whether the device has proved it is a pad (it sent a key no keyboard
    /// has). Answers whether this is news.
    pub fn learn(&mut self, device: u64) -> bool {
        let fresh = !self.devices.contains_key(&device);
        self.devices.entry(device).or_default();
        fresh
    }

    /// Whether the device has proved it is a pad.
    pub fn is_pad(&self, device: u64) -> bool {
        self.devices.contains_key(&device)
    }

    /// One button on one device.
    ///
    /// The edges are idempotent, which is this module's whole dedup: a press
    /// on a button already down is the platform repeating itself (Android
    /// repeats a held key; a driver may report one press twice), and a release
    /// of a button that is not down has nothing to release — a lost focus drops
    /// the state, so the release that follows must be silent, not a second up.
    /// Only the first holder is a *real* use of the pad: a repeat does not hide
    /// the on-screen pad again after the player brought it back.
    pub fn button(&mut self, device: u64, button: u8, pressed: bool) -> Changes {
        if !is_engine_button(button) {
            return Changes::none();
        }
        let held = self.devices.entry(device).or_default();
        if pressed {
            let fresh = held.buttons.insert(button);
            return if fresh {
                Changes::real().push(Event::PadButton {
                    button,
                    pressed: true,
                })
            } else {
                // The same press through another channel, or the platform
                // repeating a held key: not a new use, so it must not hide a
                // pad the player just showed.
                Changes::none()
            };
        }
        if !held.buttons.remove(&button) {
            return Changes::none();
        }
        Changes::none().push(Event::PadButton {
            button,
            pressed: false,
        })
    }

    /// A stick axis. The deadzone is the engine's (`JAXIS_THRESHOLD`), and it
    /// is also what decides that the player really pushed the stick.
    pub fn axis(&mut self, device: u64, axis: u8, value: i16) -> Changes {
        let held = self.devices.entry(device).or_default();
        let slot = match axis {
            AXIS_LEFT_X => &mut held.stick.0,
            AXIS_LEFT_Y => &mut held.stick.1,
            _ => return Changes::none(),
        };
        if *slot == value {
            return Changes::none();
        }
        *slot = value;
        let push = held.stick.0.abs() > STICK_DEADZONE || held.stick.1.abs() > STICK_DEADZONE;
        let fresh = push && !held.pushed;
        held.pushed = push;
        let mut changes = Changes::none().push(Event::PadAxis { axis, value });
        if fresh {
            changes.real = true;
        }
        changes
    }

    /// Lets go of everything one device holds (the focus went, the app went to
    /// the background).
    pub fn release_device(&mut self, device: u64) -> Changes {
        let Some(held) = self.devices.get_mut(&device) else {
            return Changes::none();
        };
        let mut changes = Changes::none();
        for button in std::mem::take(&mut held.buttons) {
            changes = changes.push(Event::PadButton {
                button,
                pressed: false,
            });
        }
        if held.stick != (0, 0) {
            held.stick = (0, 0);
            changes = changes
                .push(Event::PadAxis {
                    axis: AXIS_LEFT_X,
                    value: 0,
                })
                .push(Event::PadAxis {
                    axis: AXIS_LEFT_Y,
                    value: 0,
                });
        }
        held.pushed = false;
        changes
    }

    /// Lets go of everything every pad holds, and forgets what they held.
    ///
    /// The state must be forgotten here and not only in the engine's copy: a
    /// button the source still believed was down would swallow its own next
    /// press.
    pub fn release_all(&mut self) -> Changes {
        let devices: Vec<u64> = self.devices.keys().copied().collect();
        let mut changes = Changes::none();
        for device in devices {
            changes = merge(changes, self.release_device(device));
        }
        changes
    }
}

/* ---- the platform's keys, as the pad's buttons ------------------------ */

/// The engine button an Android key code is.
///
/// `KEYCODE_BUTTON_*` and the D-pad's own codes; the numbers are Android's
/// (`android.view.KeyEvent`), not ours.
pub fn android_button(code: u32) -> Option<u8> {
    Some(match code {
        96 => A,              // KEYCODE_BUTTON_A
        97 => B,              // KEYCODE_BUTTON_B
        99 => X,              // KEYCODE_BUTTON_X
        100 => Y,             // KEYCODE_BUTTON_Y
        109 => BACK,          // KEYCODE_BUTTON_SELECT
        110 => GUIDE,         // KEYCODE_BUTTON_MODE
        108 => START,         // KEYCODE_BUTTON_START
        106 => LEFTSTICK,     // KEYCODE_BUTTON_THUMBL
        107 => RIGHTSTICK,    // KEYCODE_BUTTON_THUMBR
        102 => LEFTSHOULDER,  // KEYCODE_BUTTON_L1
        103 => RIGHTSHOULDER, // KEYCODE_BUTTON_R1
        19 => DPAD_UP,        // KEYCODE_DPAD_UP
        20 => DPAD_DOWN,      // KEYCODE_DPAD_DOWN
        21 => DPAD_LEFT,      // KEYCODE_DPAD_LEFT
        22 => DPAD_RIGHT,     // KEYCODE_DPAD_RIGHT
        _ => return None,
    })
}

/* ---- the process's one source ------------------------------------------ */

static PADS: Mutex<Pads> = Mutex::new(Pads::EMPTY);

fn with_pads<R>(action: impl FnOnce(&mut Pads) -> R) -> R {
    let mut guard = PADS.lock().unwrap_or_else(|poison| poison.into_inner());
    action(&mut guard)
}

/// Android's `InputDevice.SOURCE_DPAD`, `SOURCE_GAMEPAD` and
/// `SOURCE_JOYSTICK`, with the class bits they share with every other button
/// device (`SOURCE_CLASS_BUTTON`) taken out: the *source* bits alone are what
/// say "this is a pad". `SOURCE_DPAD` is a pad whose only input is the D-pad
/// (a small controller, a remote): it has no `KEYCODE_BUTTON_A`, so without it
/// the launcher would never learn that a pad exists — but a device that also
/// has `SOURCE_KEYBOARD` is a keyboard's arrow keys (Android's Virtual
/// keyboard, `adb shell input keyevent`, is `KEYBOARD | DPAD`) and is not a
/// pad.
pub const SOURCE_KEYBOARD: i32 = 0x0000_0101;
pub const SOURCE_DPAD: i32 = 0x0000_0200;
/// The class bit every button device sets (`SOURCE_CLASS_BUTTON`).
pub const SOURCE_CLASS_MASK: i32 = 0x0000_00ff;
pub const SOURCE_GAMEPAD: i32 = 0x0000_0400;
pub const SOURCE_JOYSTICK: i32 = 0x0100_0000;

/// Every source bit that makes a device a pad.
pub const PAD_BITS: i32 = SOURCE_GAMEPAD | SOURCE_JOYSTICK;

/// Whether a source mask is a pad's.
///
/// A gamepad or a joystick is one. A D-pad-only device is one too, unless it
/// is also a keyboard: Android's Virtual keyboard (what `adb shell input
/// keyevent` injects from) is `KEYBOARD | DPAD`, and its arrows must stay the
/// keyboard's.
///
/// The host application's input device listener applies this rule before it
/// reports a device, so the engine never sees a keyboard as a pad.
pub fn mask_is_pad(sources: i32) -> bool {
    // `SOURCE_KEYBOARD` includes the class bit every button device shares
    // (`0x1`), so the keyboard test uses the bit above it: a D-pad-only
    // device's `0x201` must not look like a keyboard because of `0x1`.
    const KEYBOARD: i32 = SOURCE_KEYBOARD & !SOURCE_CLASS_MASK;
    sources & PAD_BITS != 0 || (sources & SOURCE_DPAD != 0 && sources & KEYBOARD == 0)
}

/// Whether the device has proved it is a pad.
pub fn is_pad_device(device: u64) -> bool {
    with_pads(|pads| pads.is_pad(device))
}

/// Remembers that a device is a pad (its D-pad and its stick are its own from
/// now on). Answers whether that was news, so the log says it once.
pub fn learn(device: u64) -> bool {
    let fresh = with_pads(|pads| pads.learn(device));
    if fresh {
        crate::host::log("pad: a controller's input arrived; its D-pad and stick are its own");
    }
    fresh
}

/// One pad button, from the loop thread.
///
/// A press and its release are logged once each: that one line is how a player
/// (or a test on an emulator) can tell that the pad's buttons arrive at all,
/// and which engine button each of them became.
pub fn pad_button(device: u64, button: u8, pressed: bool) -> Changes {
    let changes = with_pads(|pads| pads.button(device, button, pressed));
    if !changes.events.is_empty() {
        crate::host::log(&format!(
            "pad: button {button} {}",
            if pressed { "down" } else { "up" }
        ));
    }
    changes
}

/// One stick axis, from the host.
///
/// The event is the device's own input, so it proves the device is a pad the way
/// a pad key does: the host only forwards joystick/gamepad motion, and the
/// native path learned a pad from its motion too ([`learn`]).
///
/// It is not a *use* of the pad: `real` stays the deadzone's answer
/// (`Pads::axis`), so drift inside it never hides the on-screen controls.
pub fn axis(device: u64, axis: u8, value: i16) -> Changes {
    if axis != AXIS_LEFT_X && axis != AXIS_LEFT_Y {
        return Changes::none();
    }
    learn(device);
    let changes = with_pads(|pads| pads.axis(device, axis, value));
    if changes.real {
        crate::host::log(&format!(
            "pad: the left stick went past its deadzone (axis {axis} at {value})"
        ));
    }
    changes
}

/// Lets go of everything every pad holds, and forgets what they held: a lost
/// focus, the app in the background, a resize, the pause menu.
pub fn release_all() -> Changes {
    with_pads(|pads| pads.release_all())
}

/// The one pad's name, for the launcher's indicator.
pub fn name() -> Option<String> {
    with_pads(|pads| pads.name().map(str::to_owned))
}

/// Whether any pad is connected.
pub fn connected() -> bool {
    with_pads(|pads| pads.connected())
}

/* ---- hot-plug, from the host ------------------------------------------- */

/// The platform's input device listener saw a pad appear.
///
/// `sources` is Android's `InputDevice.getSources()`; a device that is not a
/// pad (a keyboard, a touchscreen, the platform's own virtual devices) is
/// refused here, so nothing downstream has to filter it, and the engine hears
/// nothing about it. Answers whether the device was taken as a pad.
pub fn device_added(id: i32, name: &str, sources: i32) -> bool {
    if !mask_is_pad(sources) {
        return false;
    }
    crate::host::log(&format!(
        "pad: {name} connected (device {id}, sources {sources:#x})"
    ));
    for event in with_pads(|pads| pads.device_added(id, name)).events {
        crate::window::post_event(&event);
    }
    true
}

/// The platform's input device listener saw a pad go away.
///
/// Everything the pads held is let go: a button believed to be down across a
/// disconnect would swallow its next press, so the release is queued on the
/// engine's input path even when the device's own state is stale. The host is
/// told once the last pad is gone. Answers whether the device was a known pad.
pub fn device_removed(id: i32) -> bool {
    let (known, changes) = with_pads(|pads| {
        let known = pads.knows(id);
        (known, pads.device_removed(id))
    });
    if !known {
        return false;
    }
    if !changes.events.is_empty() {
        crate::host::log(&format!("pad: device {id} disconnected"));
    }
    for event in changes.events {
        crate::window::post_event(&event);
    }
    true
}

/// Forgets every device, sources and all (a test, or a new process's start).
#[cfg(test)]
fn reset_for_test() {
    with_pads(|pads| *pads = Pads::EMPTY);
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD: u64 = 7;

    #[test]
    fn one_press_is_one_button_until_it_is_released() {
        let mut pads = Pads::EMPTY;
        let pressed = pads.button(PAD, A, true);
        assert_eq!(
            pressed.events,
            vec![Event::PadButton {
                button: A,
                pressed: true
            }]
        );
        assert!(pressed.real);

        let again = pads.button(PAD, A, true);
        assert!(again.events.is_empty(), "Android repeats a held key");
        assert!(
            !again.real,
            "a repeat is the same press, not a new use of the pad"
        );

        let released = pads.button(PAD, A, false);
        assert_eq!(
            released.events,
            vec![Event::PadButton {
                button: A,
                pressed: false
            }]
        );
        assert!(!released.real, "letting go is not a use of the pad");
        // A release with nothing held is silent.
        assert!(pads.button(PAD, A, false).events.is_empty());
    }

    #[test]
    fn a_press_the_platform_reports_twice_is_one_button() {
        // Android repeats a held key, and a pad's driver may report one press
        // through two channels: the second report must not double-count, and
        // one release must be enough to let the button go.
        let mut pads = Pads::EMPTY;
        let first = pads.button(PAD, DPAD_LEFT, true);
        assert_eq!(first.events.len(), 1);
        assert!(pads.button(PAD, DPAD_LEFT, true).events.is_empty());

        let released = pads.button(PAD, DPAD_LEFT, false);
        assert_eq!(
            released.events,
            vec![Event::PadButton {
                button: DPAD_LEFT,
                pressed: false
            }]
        );
        // The duplicate report's own release has nothing left to release.
        assert!(pads.button(PAD, DPAD_LEFT, false).events.is_empty());
    }

    #[test]
    fn a_release_after_a_lost_focus_is_silent() {
        let mut pads = Pads::EMPTY;
        pads.button(PAD, A, true);
        pads.release_all();
        // The player is still holding A when the window comes back: the up
        // that arrives belongs to a press this source has forgotten.
        assert!(pads.button(PAD, A, false).events.is_empty());
        // And the next press works: nothing is stuck down.
        assert_eq!(pads.button(PAD, A, true).events.len(), 1);
    }

    #[test]
    fn a_stick_inside_the_deadzone_is_not_a_use_of_the_pad() {
        let mut pads = Pads::EMPTY;
        let drift = pads.axis(PAD, AXIS_LEFT_X, STICK_DEADZONE - 1);
        assert_eq!(
            drift.events,
            vec![Event::PadAxis {
                axis: AXIS_LEFT_X,
                value: STICK_DEADZONE - 1
            }],
            "the value still reaches the game"
        );
        assert!(!drift.real, "drift must never hide the on-screen pad");

        let push = pads.axis(PAD, AXIS_LEFT_X, STICK_DEADZONE + 1);
        assert!(push.real);
        // Still past the deadzone: the pad has already been reported as used.
        assert!(!pads.axis(PAD, AXIS_LEFT_X, STICK_DEADZONE + 2000).real);
        // Back inside, then out again: a new push.
        assert!(!pads.axis(PAD, AXIS_LEFT_X, 0).real);
        assert!(pads.axis(PAD, AXIS_LEFT_X, STICK_DEADZONE + 1).real);
    }

    #[test]
    fn an_unchanged_axis_value_is_not_an_event() {
        let mut pads = Pads::EMPTY;
        assert_eq!(pads.axis(PAD, AXIS_LEFT_Y, -20_000).events.len(), 1);
        assert!(pads.axis(PAD, AXIS_LEFT_Y, -20_000).events.is_empty());
        assert!(
            pads.axis(PAD, 5, 12).events.is_empty(),
            "only the stick's two axes are the pad's"
        );
    }

    #[test]
    fn a_device_that_goes_away_releases_what_it_held() {
        let mut pads = Pads::EMPTY;
        pads.device_added(3, "Thor pad");
        pads.button(PAD, A, true);
        pads.axis(PAD, AXIS_LEFT_Y, 20_000);

        let gone = pads.device_removed(3);
        assert!(gone.events.contains(&Event::PadButton {
            button: A,
            pressed: false
        }));
        assert!(gone.events.contains(&Event::PadAxis {
            axis: AXIS_LEFT_Y,
            value: 0
        }));
        assert_eq!(
            gone.events.last(),
            Some(&Event::PadRemoved),
            "the last pad's departure is one event"
        );
        assert!(!pads.connected());

        // A stray release after the device is gone is silent.
        assert!(pads.button(PAD, A, false).events.is_empty());
    }

    #[test]
    fn two_pads_release_only_the_one_that_went_away() {
        let mut pads = Pads::EMPTY;
        pads.device_added(3, "first");
        pads.device_added(4, "second");
        pads.button(7, A, true);
        pads.button(8, B, true);

        let gone = pads.device_removed(3);
        // A disconnect cannot tell which of two pads held what, so it lets go
        // of everything: a button stuck down is worse than a press a player
        // repeats.
        assert!(
            gone.events
                .iter()
                .all(|event| !matches!(event, Event::PadButton { pressed: true, .. }))
        );
        assert!(pads.connected(), "the second pad is still there");
        assert!(
            !gone.events.contains(&Event::PadRemoved),
            "one pad is left, so the launcher still has a controller"
        );
        // The button was let go by the disconnect, so another release is
        // silent, and the next press is a new press.
        assert!(pads.button(8, B, false).events.is_empty());
        assert_eq!(pads.button(8, B, true).events.len(), 1);
    }

    #[test]
    fn losing_the_focus_lets_go_of_everything_and_forgets_it() {
        let mut pads = Pads::EMPTY;
        pads.button(PAD, A, true);
        pads.button(PAD, DPAD_LEFT, true);
        assert_eq!(pads.release_all().events.len(), 2);

        // The state is forgotten, so the same press works again.
        assert_eq!(pads.button(PAD, A, true).events.len(), 1);
    }

    #[test]
    fn a_dpad_press_through_two_channels_is_one_button() {
        // A pad that reports its D-pad both as `KEY_UP` and as a hat produces
        // two presses of the same engine button. The second is not a new use
        // (so it cannot undo the player's SHOW PAD), and one release lets go.
        let mut pads = Pads::EMPTY;
        let key = pads.button(PAD, DPAD_LEFT, true);
        assert_eq!(key.events.len(), 1);
        assert!(key.real);
        let hat = pads.button(PAD, DPAD_LEFT, true);
        assert!(hat.events.is_empty());
        assert!(!hat.real);
        assert_eq!(pads.button(PAD, DPAD_LEFT, false).events.len(), 1);
        assert!(pads.button(PAD, DPAD_LEFT, false).events.is_empty());
    }

    #[test]
    fn only_the_engine_range_is_a_pad_button() {
        let mut pads = Pads::EMPTY;
        assert!(pads.button(PAD, 200, true).events.is_empty());
    }

    #[test]
    fn the_system_back_is_not_a_pad_button() {
        // Android's Back is `Event::Back`, never RGSS B and never a pad button.
        for code in [4u32, 111, 84] {
            assert_eq!(android_button(code), None, "code {code} is not a button");
        }
    }

    /// Drains the engine's queue, translated: what the engine's loop would see.
    fn engine_events() -> Vec<Event> {
        let mut events = Vec::new();
        while let Some(raw) = crate::window::wait_event(0) {
            if let Some(event) = crate::window::application_event(&raw) {
                events.push(event);
            }
        }
        events
    }

    #[test]
    fn a_hot_plug_from_the_host_is_filtered_by_its_sources() {
        let _guard = crate::test_lock::the_shared_state();
        reset_for_test();
        crate::window::clear_events();

        // A keyboard's, a mouse's and an unrouted event's masks are not pads,
        // and the engine hears nothing about them.
        for sources in [SOURCE_KEYBOARD, 0x0000_0801, 0, 0x0000_0301] {
            assert!(
                !device_added(5, "Keyboard", sources),
                "{sources:#x} is not a pad"
            );
        }
        assert!(!connected(), "no pad was learned");
        assert!(engine_events().is_empty(), "nothing was queued");

        // A pad is renamed for the engine once; the platform repeating the
        // listener's callback is not a second device.
        assert!(device_added(5, "Thor pad", SOURCE_GAMEPAD));
        assert!(device_added(5, "Thor pad", SOURCE_GAMEPAD));
        assert_eq!(
            engine_events(),
            vec![Event::PadAdded {
                name: "Thor pad".to_string()
            }]
        );
        assert!(connected());
        assert_eq!(name().as_deref(), Some("Thor pad"));
        reset_for_test();
        crate::window::clear_events();
    }

    #[test]
    fn a_disconnect_lets_go_of_the_stale_state_on_the_engine_path() {
        let _guard = crate::test_lock::the_shared_state();
        reset_for_test();
        crate::window::clear_events();

        assert!(device_added(9, "Pad", SOURCE_JOYSTICK));
        assert_eq!(
            engine_events(),
            vec![Event::PadAdded {
                name: "Pad".to_string()
            }]
        );
        // What the device held when it was pulled out, through the same state
        // the JNI button and axis calls use.
        let held = with_pads(|pads| {
            let mut changes = pads.button(9, A, true);
            changes = merge(changes, pads.button(9, DPAD_LEFT, true));
            changes = merge(changes, pads.axis(9, AXIS_LEFT_Y, -20_000));
            changes
        });
        assert_eq!(held.events.len(), 3);

        // The disconnect releases it all, and says the last pad is gone.
        assert!(device_removed(9));
        let events = engine_events();
        assert!(events.contains(&Event::PadButton {
            button: A,
            pressed: false
        }));
        assert!(events.contains(&Event::PadButton {
            button: DPAD_LEFT,
            pressed: false
        }));
        assert!(events.contains(&Event::PadAxis {
            axis: AXIS_LEFT_Y,
            value: 0
        }));
        assert_eq!(events.last(), Some(&Event::PadRemoved));

        // The state is forgotten: the same device's next press works, and a
        // second removal is not news.
        assert!(!device_removed(9));
        assert!(engine_events().is_empty());
        assert!(!connected());
        reset_for_test();
        crate::window::clear_events();
    }

    #[test]
    fn one_of_two_pads_leaving_keeps_the_other_and_the_controller_indicator() {
        let _guard = crate::test_lock::the_shared_state();
        reset_for_test();
        crate::window::clear_events();

        assert!(device_added(3, "first", SOURCE_GAMEPAD));
        assert!(device_added(4, "second", SOURCE_GAMEPAD));
        assert!(device_removed(3));
        let events = engine_events();
        assert!(
            !events.contains(&Event::PadRemoved),
            "a pad is still connected"
        );
        assert!(
            events
                .iter()
                .all(|event| !matches!(event, Event::PadButton { pressed: true, .. }))
        );
        assert!(connected());

        // An id the listener never reported changes nothing.
        assert!(!device_removed(42));
        assert!(engine_events().is_empty());
        reset_for_test();
        crate::window::clear_events();
    }

    #[test]
    fn a_stick_position_is_the_pad_speaking_but_drift_is_not_a_use() {
        let _guard = crate::test_lock::the_shared_state();
        reset_for_test();
        crate::window::clear_events();

        assert!(!is_pad_device(9), "nothing has proved the device yet");
        // Drift inside the deadzone: the device is learned from its own stick
        // (the native path learned a pad from its motion), and the value still
        // reaches the game. It is not past the deadzone, so it is no *use* of
        // the pad: the on-screen controls stay.
        let drift = axis(9, AXIS_LEFT_X, STICK_DEADZONE / 4);
        assert!(is_pad_device(9), "the stick proved the device is a pad");
        assert_eq!(
            drift.events,
            vec![Event::PadAxis {
                axis: AXIS_LEFT_X,
                value: STICK_DEADZONE / 4
            }]
        );
        assert!(!drift.real, "drift must never hide the on-screen pad");
        // Learned once: the same device's next axis is not news.
        assert!(!learn(9));
        // Past the deadzone is a real use of the pad.
        assert!(axis(9, AXIS_LEFT_X, STICK_DEADZONE + 1).real);

        // An axis that is not the stick's is not the pad's voice.
        reset_for_test();
        assert!(!is_pad_device(12));
        assert!(axis(12, 7, STICK_DEADZONE + 1).events.is_empty());
        assert!(!is_pad_device(12));

        reset_for_test();
        crate::window::clear_events();
    }

    #[test]
    fn a_source_mask_is_a_pads_only_with_dpad_gamepad_or_joystick() {
        // Android's own numbers: SOURCE_DPAD = 0x201, SOURCE_GAMEPAD = 0x401,
        // SOURCE_JOYSTICK = 0x01000010, SOURCE_KEYBOARD = 0x101, and the low
        // nibble is the class every button device has.
        assert!(mask_is_pad(0x0000_0201), "a D-pad-only controller");
        assert!(mask_is_pad(0x0000_0401), "a gamepad's sources");
        assert!(mask_is_pad(0x0100_0010), "a joystick's sources");
        assert!(mask_is_pad(0x0100_0401), "both");
        assert!(
            !mask_is_pad(0x0000_0301),
            "Android's Virtual keyboard is KEYBOARD | DPAD: its arrows are keys"
        );
        assert!(
            !mask_is_pad(0x0000_0001),
            "a plain button device is not a pad"
        );
        assert!(!mask_is_pad(0x0000_0101), "a keyboard is not a pad");
        assert!(!mask_is_pad(0x0000_0801), "a mouse is not a pad");
        assert!(!mask_is_pad(0), "an injected event carries no source");
    }
}
