//! Key state the engine reads once per frame, without losing short presses.
//!
//! RGSS polls the keyboard: `Input.update` takes a snapshot each frame and
//! compares it with the previous one to tell a new press (`trigger?`) from a
//! held key (`press?`). Key *events* arrive in between, at any time. A tap
//! whose press and release both land between two snapshots would be
//! invisible if the snapshot showed only what is held right now.
//!
//! [`KeyLatch`] keeps, per key, the queue of state changes the engine has
//! not seen yet, and hands out one per snapshot:
//!
//! * a tap shorter than a frame is down in exactly one snapshot, then up;
//! * several taps within one slow frame are replayed one after another, so
//!   none of them is lost;
//! * a release followed by a new press within one frame shows up, then down,
//!   so the second press is a fresh trigger rather than a continued hold;
//! * a key held across snapshots stays down, and OS key repeat is ignored.
//!
//! Nothing here depends on frame timing, so a slow frame (a map loading, a
//! weak phone, fast-forward) cannot swallow input.

use std::collections::VecDeque;

/// Number of key slots: one per scancode (USB HID usage IDs, 0..512).
pub const KEY_COUNT: usize = 512;

/// Most state changes kept per key. A burst beyond this drops its newest
/// press/release pairs; the final state is always kept.
const MAX_PENDING: usize = 16;

/// One source of key presses.
///
/// The same key can be held by a physical keyboard, by the on-screen pad and
/// by a shortcut at once. Release is not the same as "key up": letting go of
/// one source must not lift a key another source still holds, so every press
/// remembers which sources hold it and the engine only sees an up when the
/// last one lets go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source(pub u8);

impl Source {
    /// The device's own keyboard (a physical keyboard, the soft keyboard).
    pub const KEYBOARD: Self = Self(1 << 0);
    /// The on-screen pad's controls, and a physical pad's mapped buttons.
    pub const PAD: Self = Self(1 << 1);
    /// A pad button reassigned to a keyboard shortcut.
    pub const SHORTCUT_PAD: Self = Self(1 << 2);
    /// A shortcut on the main screen's Extra Keys bar.
    pub const SHORTCUT_BAR: Self = Self(1 << 3);
    /// A shortcut on the second screen's panel.
    pub const SHORTCUT_PANEL: Self = Self(1 << 4);

    /// Every source a shortcut can come from.
    pub const ALL_SHORTCUTS: &'static [Self] =
        &[Self::SHORTCUT_PAD, Self::SHORTCUT_BAR, Self::SHORTCUT_PANEL];

    const fn bit(self) -> u8 {
        self.0
    }
}

/// Per-key state; see the module docs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Key {
    /// What the last snapshot reported.
    reported: bool,
    /// State changes not reported yet, alternating, oldest first; the last
    /// one is where the key is now.
    pending: VecDeque<bool>,
    /// The sources holding the key down right now.
    sources: u8,
}

impl Key {
    /// Where the key is now.
    fn current(&self) -> bool {
        self.pending.back().copied().unwrap_or(self.reported)
    }

    fn set(&mut self, down: bool) {
        if self.current() == down {
            // OS key repeat, or a release of a key that is not down.
            return;
        }
        if self.pending.len() >= MAX_PENDING {
            // Changes alternate, so dropping the newest one leaves the key
            // in the state being requested.
            self.pending.pop_back();
        } else {
            self.pending.push_back(down);
        }
    }

    /// One more source holds the key; only the first one makes a down edge.
    fn hold(&mut self, source: Source) {
        let had = self.sources;
        self.sources |= source.bit();
        if had == 0 {
            self.set(true);
        }
    }

    /// One source lets go; only the last one makes an up edge.
    fn let_go(&mut self, source: Source) {
        let had = self.sources;
        self.sources &= !source.bit();
        if had != 0 && self.sources == 0 {
            self.set(false);
        }
    }
}

/// Keyboard state shared between the event side and the engine's poll.
#[derive(Debug, Clone)]
pub struct KeyLatch {
    keys: Vec<Key>,
}

impl Default for KeyLatch {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyLatch {
    pub fn new() -> Self {
        Self {
            keys: vec![Key::default(); KEY_COUNT],
        }
    }

    /// A key went down. Out-of-range scancodes are ignored.
    pub fn press(&mut self, scancode: usize) {
        self.press_from(Source::KEYBOARD, scancode);
    }

    /// A key went up. Out-of-range scancodes are ignored.
    pub fn release(&mut self, scancode: usize) {
        self.release_from(Source::KEYBOARD, scancode);
    }

    /// A key went down from a named source.
    ///
    /// Repeated presses from the same source are one press (a device repeating
    /// a held key), and a second source pressing a key already down changes
    /// nothing the engine sees: the key stays down until every source lets go.
    pub fn press_from(&mut self, source: Source, scancode: usize) {
        if let Some(key) = self.keys.get_mut(scancode) {
            key.hold(source);
        }
    }

    /// A key went up from a named source; the key is released only when no
    /// other source still holds it.
    pub fn release_from(&mut self, source: Source, scancode: usize) {
        if let Some(key) = self.keys.get_mut(scancode) {
            key.let_go(source);
        }
    }

    /// One source lets go of everything it held: a lost focus, a closed menu, a
    /// finger lifted from a shortcut bar. Keys another source holds stay down.
    pub fn release_source(&mut self, source: Source) {
        for key in &mut self.keys {
            key.let_go(source);
        }
    }

    /// Lets go of every key, e.g. when the window loses focus. Presses the
    /// engine has not seen are dropped too: they belong to a moment the
    /// player has left.
    pub fn release_all(&mut self) {
        for key in &mut self.keys {
            key.sources = 0;
            key.pending.clear();
            if key.reported {
                key.pending.push_back(false);
            }
        }
    }

    /// The engine's poll: writes one byte per key (1 = down) into `out` and
    /// advances every key by at most one state change.
    pub fn snapshot(&mut self, out: &mut [u8]) {
        for (index, key) in self.keys.iter_mut().enumerate() {
            if let Some(next) = key.pending.pop_front() {
                key.reported = next;
            }
            if let Some(slot) = out.get_mut(index) {
                *slot = u8::from(key.reported);
            }
        }
    }

    /// Whether every key is up with nothing left to report.
    pub fn is_idle(&self) -> bool {
        self.keys
            .iter()
            .all(|key| !key.reported && key.pending.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTER: usize = 40;
    const LEFT: usize = 80;

    /// Takes a snapshot and returns whether `scancode` was down in it.
    fn poll(latch: &mut KeyLatch, scancode: usize) -> bool {
        let mut out = [0u8; KEY_COUNT];
        latch.snapshot(&mut out);
        out[scancode] == 1
    }

    #[test]
    fn a_tap_between_two_frames_is_seen_exactly_once() {
        let mut latch = KeyLatch::new();
        latch.press(ENTER);
        latch.release(ENTER);

        assert!(poll(&mut latch, ENTER), "the tap must reach the game");
        assert!(!poll(&mut latch, ENTER), "and be released the frame after");
        assert!(!poll(&mut latch, ENTER));
        assert!(latch.is_idle());
    }

    #[test]
    fn a_held_key_stays_down_until_released() {
        let mut latch = KeyLatch::new();
        latch.press(LEFT);
        for _ in 0..5 {
            assert!(poll(&mut latch, LEFT));
        }
        latch.release(LEFT);
        assert!(!poll(&mut latch, LEFT));
        assert!(latch.is_idle());
    }

    #[test]
    fn a_quick_release_and_press_is_a_new_trigger() {
        let mut latch = KeyLatch::new();
        latch.press(ENTER);
        assert!(poll(&mut latch, ENTER));

        // Within one frame: let go and press again.
        latch.release(ENTER);
        latch.press(ENTER);

        assert!(!poll(&mut latch, ENTER), "the game must see the release");
        assert!(poll(&mut latch, ENTER), "then the new press");
        assert!(poll(&mut latch, ENTER), "which is still held");
    }

    #[test]
    fn a_second_tap_within_one_frame_is_not_lost() {
        let mut latch = KeyLatch::new();
        latch.press(ENTER);
        assert!(poll(&mut latch, ENTER));

        // Release, tap again, all before the next frame.
        latch.release(ENTER);
        latch.press(ENTER);
        latch.release(ENTER);

        assert!(!poll(&mut latch, ENTER), "first press ends");
        assert!(poll(&mut latch, ENTER), "the second tap reaches the game");
        assert!(!poll(&mut latch, ENTER), "and ends");
        assert!(latch.is_idle());
    }

    #[test]
    fn two_whole_taps_between_frames_are_two_presses() {
        // A slow frame: both taps land before the engine polls once.
        let mut latch = KeyLatch::new();
        latch.press(ENTER);
        latch.release(ENTER);
        latch.press(ENTER);
        latch.release(ENTER);

        let seen: Vec<bool> = (0..5).map(|_| poll(&mut latch, ENTER)).collect();
        assert_eq!(seen, [true, false, true, false, false]);
        assert!(latch.is_idle());
    }

    #[test]
    fn key_repeat_does_not_restart_a_press() {
        let mut latch = KeyLatch::new();
        latch.press(LEFT);
        assert!(poll(&mut latch, LEFT));
        latch.press(LEFT);
        latch.press(LEFT);
        assert!(poll(&mut latch, LEFT));
        latch.release(LEFT);
        assert!(!poll(&mut latch, LEFT));
    }

    #[test]
    fn many_slow_frames_do_not_lose_a_tap() {
        // The engine may not poll for a long time (a map loading); the tap
        // must still arrive.
        let mut latch = KeyLatch::new();
        latch.press(ENTER);
        latch.release(ENTER);
        latch.press(LEFT);
        latch.release(LEFT);

        let mut out = [0u8; KEY_COUNT];
        latch.snapshot(&mut out);
        assert_eq!((out[ENTER], out[LEFT]), (1, 1));
        latch.snapshot(&mut out);
        assert_eq!((out[ENTER], out[LEFT]), (0, 0));
    }

    #[test]
    fn release_all_lets_go_of_reported_keys_once() {
        let mut latch = KeyLatch::new();
        latch.press(LEFT);
        assert!(poll(&mut latch, LEFT));
        latch.press(ENTER);

        latch.release_all();

        let mut out = [0u8; KEY_COUNT];
        latch.snapshot(&mut out);
        assert_eq!(out[LEFT], 0, "a held key is released");
        assert_eq!(out[ENTER], 0, "an unseen press is dropped");
        assert!(latch.is_idle());
    }

    #[test]
    fn one_source_letting_go_does_not_lift_anothers_press() {
        let mut latch = KeyLatch::new();
        latch.press_from(Source::KEYBOARD, ENTER);
        latch.press_from(Source::SHORTCUT_PAD, ENTER);
        assert!(poll(&mut latch, ENTER), "one down edge for both");

        latch.release_from(Source::SHORTCUT_PAD, ENTER);
        assert!(poll(&mut latch, ENTER), "the keyboard still holds the key");

        latch.release_from(Source::KEYBOARD, ENTER);
        assert!(!poll(&mut latch, ENTER), "now the key is up");
        assert!(latch.is_idle());

        // The other order releases just the same.
        latch.press_from(Source::SHORTCUT_BAR, LEFT);
        latch.press_from(Source::KEYBOARD, LEFT);
        latch.release_from(Source::KEYBOARD, LEFT);
        assert!(poll(&mut latch, LEFT));
        latch.release_from(Source::SHORTCUT_BAR, LEFT);
        assert!(!poll(&mut latch, LEFT));
    }

    #[test]
    fn a_repeat_from_the_same_source_is_one_press() {
        let mut latch = KeyLatch::new();
        latch.press_from(Source::SHORTCUT_PANEL, ENTER);
        latch.press_from(Source::SHORTCUT_PANEL, ENTER);
        assert!(poll(&mut latch, ENTER));
        latch.release_from(Source::SHORTCUT_PANEL, ENTER);
        assert!(!poll(&mut latch, ENTER));
        // A release with nothing held changes nothing either.
        latch.release_from(Source::SHORTCUT_PANEL, ENTER);
        assert!(latch.is_idle());
    }

    #[test]
    fn a_source_letting_go_of_everything_leaves_the_others() {
        let mut latch = KeyLatch::new();
        latch.press_from(Source::KEYBOARD, ENTER);
        latch.press_from(Source::SHORTCUT_BAR, LEFT);
        latch.release_source(Source::SHORTCUT_BAR);

        // The bar's press was never reported, so the engine still sees it once
        // (a tap shorter than a frame is not lost), then the release.
        let mut out = [0u8; KEY_COUNT];
        latch.snapshot(&mut out);
        assert_eq!(out[ENTER], 1, "the keyboard is untouched");
        assert_eq!(out[LEFT], 1, "the tap reaches the game");
        latch.snapshot(&mut out);
        assert_eq!(out[ENTER], 1, "the keyboard is still down");
        assert_eq!(out[LEFT], 0, "the bar let go");
    }

    #[test]
    fn release_all_forgets_every_source() {
        let mut latch = KeyLatch::new();
        latch.press_from(Source::SHORTCUT_PAD, ENTER);
        latch.press_from(Source::KEYBOARD, LEFT);
        latch.release_all();

        let mut out = [0u8; KEY_COUNT];
        latch.snapshot(&mut out);
        assert_eq!((out[ENTER], out[LEFT]), (0, 0));
        assert!(latch.is_idle());

        // Nothing is believed to be held: the next press is a new one.
        latch.press_from(Source::KEYBOARD, LEFT);
        assert!(poll(&mut latch, LEFT));
    }

    #[test]
    fn out_of_range_scancodes_are_ignored() {
        let mut latch = KeyLatch::new();
        latch.press(KEY_COUNT);
        latch.release(usize::MAX);
        assert!(latch.is_idle());
    }

    #[test]
    fn a_long_burst_is_bounded_and_ends_in_the_right_state() {
        let mut latch = KeyLatch::new();
        for _ in 0..100 {
            latch.press(ENTER);
            latch.release(ENTER);
        }
        latch.press(ENTER);

        let seen: Vec<bool> = (0..MAX_PENDING + 4)
            .map(|_| poll(&mut latch, ENTER))
            .collect();
        assert!(seen.len() > MAX_PENDING);
        assert!(*seen.last().unwrap(), "the key is still held at the end");
        let changes = seen.windows(2).filter(|pair| pair[0] != pair[1]).count();
        assert!(changes < MAX_PENDING, "the replay is bounded");
    }

    #[test]
    fn a_short_output_buffer_is_filled_as_far_as_it_goes() {
        let mut latch = KeyLatch::new();
        latch.press(4);
        let mut out = [0u8; 8];
        latch.snapshot(&mut out);
        assert_eq!(out[4], 1);
    }
}
