//! Behaviour tests for the RGSS `Input` port. Expectations are derived from
//! `runtime/mkxp-z/src/input/input.cpp`; line numbers are cited where the
//! behaviour is not obvious.

use susanoo_input::codes::{mouse, pad};
use susanoo_input::keybindings::{AxisDir, BindingDesc, default_bindings};
use susanoo_input::scancode as sc;
use susanoo_input::{ButtonCode, Input, InputSnapshot, MouseMapping, SourceDesc};

/// Frame clock: 60 Hz wall time. Repeat counts depend on frames, not seconds,
/// so the exact step does not matter as long as it is monotonic.
struct Rig {
    input: Input,
    frame: u32,
}

impl Rig {
    fn new(rgss: u32, fps: u32) -> Self {
        let mut input = Input::new(rgss, fps);
        input.set_bindings(&default_bindings(rgss));
        Self { input, frame: 0 }
    }

    fn with_bindings(rgss: u32, fps: u32, bindings: &[BindingDesc]) -> Self {
        let mut input = Input::new(rgss, fps);
        input.set_bindings(bindings);
        Self { input, frame: 0 }
    }

    /// Advances one frame with `snap`; returns the frame number (1-based).
    fn step(&mut self, snap: &InputSnapshot) -> u32 {
        self.frame += 1;
        self.input.update(snap, f64::from(self.frame) / 60.0);
        self.frame
    }

    fn now(&self) -> f64 {
        f64::from(self.frame) / 60.0
    }
}

fn keys(list: &[u16]) -> InputSnapshot {
    let mut s = InputSnapshot::default();
    for &k in list {
        s.key_down(k);
    }
    s
}

fn none() -> InputSnapshot {
    InputSnapshot::default()
}

const LEFT: i32 = 4;
const RIGHT: i32 = 6;
const UP: i32 = 8;
const DOWN: i32 = 2;

// ---- trigger / press / release -------------------------------------------

#[test]
fn key_press_trigger_and_release_edges() {
    let mut r = Rig::new(2, 60);
    // Z -> C in RGSS2/3 (defaultKbBindings2).
    let c = ButtonCode::C.0;

    r.step(&keys(&[sc::Z]));
    assert!(r.input.is_pressed(c));
    assert!(r.input.is_triggered(c));
    assert!(!r.input.is_released(c));

    r.step(&keys(&[sc::Z]));
    assert!(r.input.is_pressed(c));
    assert!(!r.input.is_triggered(c), "held key is not re-triggered");

    r.step(&none());
    assert!(!r.input.is_pressed(c));
    assert!(!r.input.is_triggered(c));
    assert!(
        r.input.is_released(c),
        "released edge on the first frame up"
    );

    r.step(&none());
    assert!(!r.input.is_released(c), "released lasts one frame");
}

#[test]
fn retrigger_after_release() {
    let mut r = Rig::new(2, 60);
    let c = ButtonCode::C.0;
    r.step(&keys(&[sc::Z]));
    r.step(&none());
    r.step(&keys(&[sc::Z]));
    assert!(r.input.is_triggered(c));
}

#[test]
fn rgss1_z_is_a_and_c_is_c() {
    let mut r = Rig::new(1, 40);
    r.step(&keys(&[sc::Z]));
    assert!(r.input.is_triggered(ButtonCode::A.0));
    assert!(!r.input.is_pressed(ButtonCode::C.0));
    r.step(&none());
    r.step(&keys(&[sc::C]));
    assert!(r.input.is_triggered(ButtonCode::C.0), "RGSS1 binds C to C");
}

#[test]
fn unknown_button_codes_read_slot_zero() {
    let mut r = Rig::new(2, 60);
    r.step(&keys(&[sc::Z]));
    for code in [0, 1, 3, 9, 10, 30, 42 + 1, -1, i32::MAX] {
        assert!(!r.input.is_pressed(code), "code {code}");
        assert!(!r.input.is_triggered(code), "code {code}");
    }
    assert!(!r.input.is_pressed(ButtonCode::NONE.0));
}

#[test]
fn shift_alias_and_static_shift_bindings() {
    let mut r = Rig::new(2, 60);
    // Only RSHIFT: the static RSHIFT binding fires Shift, and the user LSHIFT
    // binding (-> A) fires through the LSHIFT/RSHIFT alias (input.cpp:529).
    r.step(&keys(&[sc::RSHIFT]));
    assert!(r.input.is_pressed(ButtonCode::SHIFT.0));
    assert!(r.input.is_pressed(ButtonCode::A.0));
}

#[test]
fn enter_alias_keypad_enter_triggers_return_binding() {
    // RETURN -> C; KbBinding::sourceActive (input.cpp:529-545) accepts KP_ENTER
    // as RETURN, so KP_ENTER alone presses C.
    let mut r = Rig::new(2, 60);
    r.step(&keys(&[sc::KP_ENTER]));
    assert!(r.input.is_pressed(ButtonCode::C.0));
    assert!(r.input.is_triggered(ButtonCode::C.0));
    r.step(&none());
    r.step(&keys(&[sc::RETURN]));
    assert!(r.input.is_pressed(ButtonCode::C.0));
}

#[test]
fn enter_alias_return_source_uses_keypad_enter_too() {
    // Bind RETURN -> X and check KP_ENTER activates it (RETURN alias,
    // input.cpp:529-545 KbBinding::sourceActive).
    let mut r = Rig::with_bindings(2, 60, &[BindingDesc::key(sc::RETURN, ButtonCode::X)]);
    r.step(&keys(&[sc::KP_ENTER]));
    assert!(r.input.is_pressed(ButtonCode::X.0));
}

#[test]
fn static_shift_is_polled_before_user_bindings() {
    // Static bindings come first in the poll order (input.cpp:
    // appendBindings(kbStatBindings) before kbBindings). With LSHIFT and Z
    // pressed together, the Shift button wins the repeat candidate.
    let mut r = Rig::new(2, 60);
    r.step(&keys(&[sc::LSHIFT, sc::Z]));
    assert!(r.input.is_triggered(ButtonCode::SHIFT.0));
    assert!(r.input.is_triggered(ButtonCode::C.0));
    assert_eq!(r.input.count(ButtonCode::SHIFT.0), 0);
    assert!(!r.input.is_repeated(ButtonCode::C.0));
    // Shift is the repeating button now: its count advances, C's does not.
    r.step(&keys(&[sc::LSHIFT, sc::Z]));
    assert_eq!(r.input.count(ButtonCode::SHIFT.0), 1);
    assert_eq!(r.input.count(ButtonCode::C.0), 0);
}

// ---- repeat timing (button path) ----------------------------------------

/// Returns the frames (1-based) on which `button` reports `repeated` while
/// held from frame 1 for `frames` frames.
fn repeat_frames(rig: &mut Rig, scan: u16, button: i32, frames: u32) -> Vec<u32> {
    let mut hits = Vec::new();
    let snap = keys(&[scan]);
    for _ in 0..frames {
        let f = rig.step(&snap);
        if rig.input.is_repeated(button) {
            hits.push(f);
        }
    }
    hits
}

#[test]
fn rgss1_40fps_button_repeat_frames() {
    // start = ceil(0.400 / (1/40)) = 16, delay = ceil(0.100 / (1/40)) = 4.
    // Frame 1 is the candidate; count == frame - 1 afterwards; repeated when
    // count >= 16 and (count + 1) % 4 == 0, i.e. frames 20, 24, 28, ...
    let mut r = Rig::new(1, 40);
    let hits = repeat_frames(&mut r, sc::Z, ButtonCode::A.0, 30);
    assert_eq!(hits, vec![1, 20, 24, 28]);
}

#[test]
fn rgss2_60fps_button_repeat_frames() {
    // start = ceil(0.375 * 60) = 23, delay = ceil(0.1 * 60) = 6.
    // Repeated when count >= 23 and (count+1) % 6 == 0: count 23 is frame 24.
    let mut r = Rig::new(2, 60);
    let hits = repeat_frames(&mut r, sc::Z, ButtonCode::C.0, 40);
    assert_eq!(hits, vec![1, 24, 30, 36]);
}

#[test]
fn rgss3_matches_rgss2_timing() {
    let mut r = Rig::new(3, 60);
    let hits = repeat_frames(&mut r, sc::Z, ButtonCode::C.0, 37);
    assert_eq!(hits, vec![1, 24, 30, 36]);
}

#[test]
fn rgss_default_fps_when_zero() {
    // fps 0 -> 40 for RGSS1, 60 otherwise (InputPrivate constructor).
    let mut r1 = Rig::new(1, 0);
    assert_eq!(
        repeat_frames(&mut r1, sc::Z, ButtonCode::A.0, 21),
        vec![1, 20]
    );
    let mut r2 = Rig::new(2, 0);
    assert_eq!(
        repeat_frames(&mut r2, sc::Z, ButtonCode::C.0, 25),
        vec![1, 24]
    );
}

#[test]
fn recalc_repeat_changes_thresholds() {
    // RGSS2 at 40 fps: start = ceil(0.375/0.025) = 15, delay 4 -> count 15 is
    // frame 16 ((15+1) % 4 == 0).
    let mut r = Rig::new(2, 60);
    r.input.recalc_repeat(40);
    let hits = repeat_frames(&mut r, sc::Z, ButtonCode::C.0, 17);
    assert_eq!(hits, vec![1, 16]);
}

#[test]
fn recalc_repeat_zero_is_ignored() {
    let mut r = Rig::new(2, 60);
    r.input.recalc_repeat(0);
    let hits = repeat_frames(&mut r, sc::Z, ButtonCode::C.0, 25);
    assert_eq!(hits, vec![1, 24], "still the 60 fps thresholds");
}

#[test]
fn count_and_repeat_time_track_the_repeating_button() {
    let mut r = Rig::new(2, 60);
    let c = ButtonCode::C.0;
    r.step(&keys(&[sc::Z]));
    let start = r.now();
    assert_eq!(r.input.count(c), 0);
    r.step(&keys(&[sc::Z]));
    r.step(&keys(&[sc::Z]));
    assert_eq!(r.input.count(c), 2);
    // repeatTime = now - time of candidate (input.cpp:1330-1334).
    let t = r.input.repeat_time(c, r.now());
    assert!((t - (r.now() - start)).abs() < 1e-12);
    // Other buttons report nothing.
    assert_eq!(r.input.count(ButtonCode::A.0), 0);
    assert_eq!(r.input.repeat_time(ButtonCode::A.0, r.now()), 0.0);
}

#[test]
fn releasing_the_repeating_key_stops_count_but_keeps_it_stale() {
    // Quirk: `repeatCount` is not reset on release (input.cpp:1279); count()
    // only gates on `button == repeating`, so the stale count stays hidden for
    // C but is visible through count(None), i.e. count(0).
    let mut r = Rig::new(2, 60);
    for _ in 0..4 {
        r.step(&keys(&[sc::Z]));
    }
    assert_eq!(r.input.count(ButtonCode::C.0), 3);
    r.step(&none());
    assert_eq!(r.input.count(ButtonCode::C.0), 0);
    assert_eq!(
        r.input.count(ButtonCode::NONE.0),
        3,
        "stale repeatCount, input.cpp:1323"
    );
}

#[test]
fn delta_is_time_since_last_update() {
    let mut r = Rig::new(2, 60);
    r.input.update(&none(), 10.0);
    assert!((r.input.delta(10.25) - 0.25).abs() < 1e-12);
}

// ---- raw keys ------------------------------------------------------------

#[test]
fn raw_key_edges_and_repeat_one_frame_later_than_buttons() {
    // updateRaw (input.cpp:1070) only starts counting when a key is down in
    // both this and the previous frame, so raw repeats are one frame behind
    // the button path: RGSS2 frames 25, 31, ... (button path: 24, 30, ...).
    let mut r = Rig::new(2, 60);
    let z = i32::from(sc::Z);
    let snap = keys(&[sc::Z]);
    r.step(&snap);
    assert!(r.input.key_state(z, false).pressed);
    assert!(r.input.key_state(z, false).triggered);
    assert!(!r.input.key_state(z, false).repeated);

    let mut hits = Vec::new();
    for _ in 0..40 {
        let f = r.step(&snap);
        if r.input.key_state(z, false).repeated {
            hits.push(f);
        }
    }
    assert_eq!(hits, vec![25, 31, 37]);
}

#[test]
fn raw_repeat_frames_rgss1() {
    let mut r = Rig::new(1, 40);
    let z = i32::from(sc::Z);
    let snap = keys(&[sc::Z]);
    let mut hits = Vec::new();
    for _ in 0..26 {
        let f = r.step(&snap);
        if r.input.key_state(z, false).repeated {
            hits.push(f);
        }
    }
    // raw count = frame - 2; repeated at count 19 -> frame 21, then 25.
    assert_eq!(hits, vec![21, 25]);
}

#[test]
fn raw_repeat_count_and_time() {
    let mut r = Rig::new(2, 60);
    let z = i32::from(sc::Z);
    let snap = keys(&[sc::Z]);
    r.step(&snap);
    r.step(&snap);
    r.step(&snap);
    assert_eq!(r.input.key_repeat_count(z, false), 1);
    assert_eq!(r.input.key_repeat_count(i32::from(sc::A), false), 0);
    let t = r.input.key_repeat_time(z, false, r.now());
    assert!((t - (r.now() - 2.0 / 60.0)).abs() < 1e-12);
}

#[test]
fn raw_repeat_follows_lowest_scancode_held_in_both_frames() {
    // updateRaw loops ascending and returns on the first pair (input.cpp:1079):
    // A (4) is below Z (29), so A becomes the raw repeating key.
    let mut r = Rig::new(2, 60);
    let snap = keys(&[sc::Z, sc::A]);
    r.step(&snap);
    r.step(&snap);
    r.step(&snap);
    assert_eq!(r.input.key_repeat_count(i32::from(sc::A), false), 1);
    assert_eq!(r.input.key_repeat_count(i32::from(sc::Z), false), 0);
}

#[test]
fn raw_repeatcount_minus_one_quirk() {
    // rawRepeating is -1 when nothing repeats (input.cpp:1094), and the C++
    // repeatcount compares `c != rawRepeating` with no guard
    // (input.cpp:1383). So repeatcount(-1, false) returns the stale count.
    let mut r = Rig::new(2, 60);
    let snap = keys(&[sc::Z]);
    for _ in 0..5 {
        r.step(&snap);
    }
    r.step(&none());
    assert_eq!(r.input.key_repeat_count(-1, false), 3, "stale, not 0");
    assert_eq!(r.input.key_repeat_count(i32::from(sc::Z), false), 0);
}

#[test]
fn raw_out_of_range_scancode_is_never_pressed() {
    let mut r = Rig::new(2, 60);
    r.step(&keys(&[sc::Z]));
    assert_eq!(r.input.key_state(512, false), Default::default());
    assert_eq!(r.input.key_state(10_000, false), Default::default());
}

// ---- virtual keys --------------------------------------------------------

#[test]
fn vk_letters_map_to_scancodes() {
    let mut r = Rig::new(2, 60);
    r.step(&keys(&[sc::A]));
    let vk_a = r.input.key_state(0x41, true);
    assert!(vk_a.pressed && vk_a.triggered);
    assert!(
        !r.input.key_state(0x41, false).pressed,
        "raw 0x41 is scancode 65"
    );
}

#[test]
fn vk_digits_and_return_and_separator() {
    let mut r = Rig::new(2, 60);
    r.step(&keys(&[sc::NUM_9]));
    assert!(
        r.input.key_state(0x39, true).pressed,
        "VK '9' -> scancode NUM_9"
    );
    r.step(&keys(&[sc::RETURN]));
    assert!(r.input.key_state(0x0d, true).pressed);
    r.step(&keys(&[sc::RETURN]));
    // VK_SEPARATOR (0x6c) also maps to RETURN in the table (input.cpp).
    assert!(r.input.key_state(0x6c, true).pressed);
}

#[test]
fn vk_special_codes_read_logical_button_states() {
    let mut r = Rig::new(2, 60);
    // Left shift: static binding (-> Shift) and user binding (-> A).
    r.step(&keys(&[sc::LSHIFT]));
    assert!(
        r.input.key_state(0x10, true).pressed,
        "VK_SHIFT reads Shift"
    );
    assert!(r.input.key_state(0x10, true).triggered);
    assert!(
        !r.input.key_state(0x10, false).pressed,
        "raw 0x10 is scancode 16"
    );
    r.step(&none());
    assert!(r.input.key_state(0x10, true).released);
}

#[test]
fn vk_control_and_alt_read_ctrl_and_alt() {
    let mut r = Rig::new(2, 60);
    r.step(&keys(&[sc::RCTRL, sc::LALT]));
    assert!(r.input.key_state(0x11, true).pressed);
    assert!(r.input.key_state(0x12, true).pressed);
}

#[test]
fn vk_mouse_codes_read_mouse_buttons() {
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.mouse_down(mouse::BUTTON_LEFT)
        .mouse_down(mouse::BUTTON_RIGHT);
    r.step(&s);
    assert!(r.input.key_state(0x1, true).pressed, "VK_LBUTTON");
    assert!(r.input.key_state(0x2, true).pressed, "VK_RBUTTON");
    assert!(!r.input.key_state(0x4, true).pressed, "VK_MBUTTON not down");
    assert!(r.input.is_pressed(ButtonCode::MOUSE_LEFT.0));
}

#[test]
fn unmapped_vk_reads_scancode_zero() {
    // 0x07 is undefined in vKeyToScancode; operator[] yields 0 (scancode::UNKNOWN),
    // so the lookup reads raw slot 0, which is never set.
    let mut r = Rig::new(2, 60);
    r.step(&keys(&[sc::A]));
    assert!(!r.input.key_state(0x07, true).pressed);
    assert!(!r.input.key_state(-5, false).pressed);
}

#[test]
fn vk_repeatcount_does_not_special_case_modifiers() {
    // repeatcount / repeatTimeEx only do the table lookup (input.cpp:1373),
    // so VK_SHIFT (0x10) maps to 0 and compares against rawRepeating.
    let mut r = Rig::new(2, 60);
    let snap = keys(&[sc::SPACE]); // scancode 44, not 0
    r.step(&snap);
    r.step(&snap);
    assert_eq!(r.input.key_repeat_count(0x10, true), 0);
    assert_eq!(r.input.key_repeat_count(i32::from(sc::SPACE), false), 0);
    r.step(&snap);
    assert_eq!(r.input.key_repeat_count(i32::from(sc::SPACE), false), 1);
}

// ---- controller ----------------------------------------------------------

#[test]
fn pad_buttons_map_to_logical_buttons() {
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.pad_down(pad::button::X); // X -> A
    r.step(&s);
    assert!(r.input.is_pressed(ButtonCode::A.0));
    assert!(r.input.is_triggered(ButtonCode::A.0));
    let st = r.input.pad_state(i32::from(pad::button::X));
    assert!(st.pressed && st.triggered && !st.released);
}

#[test]
fn pad_repeat_uses_pad_repeat_timing() {
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.pad_down(pad::button::A);
    let mut hits = Vec::new();
    for _ in 0..25 {
        let f = r.step(&s);
        if r.input.pad_state(i32::from(pad::button::A)).repeated {
            hits.push(f);
        }
    }
    // Pad raw path (updateControllerRaw, input.cpp:1098-1122) counts from
    // frame 2: repeated at count 23 -> frame 25.
    assert_eq!(hits, vec![25]);
    assert_eq!(r.input.pad_repeat_count(i32::from(pad::button::A)), 23);
}

#[test]
fn pad_out_of_range_button_is_never_pressed() {
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.pad_down(pad::button::A);
    r.step(&s);
    assert_eq!(r.input.pad_state(21), Default::default());
    assert_eq!(r.input.pad_state(-1), Default::default());
}

#[test]
fn axis_threshold_is_strict() {
    // JAXIS_THRESHOLD = 0x4000 (keybindings.h); the comparison is strict
    // (input.cpp:585-587), so exactly +-16384 is inactive.
    let cases: &[(i16, bool, bool)] = &[
        (-16384, false, false),
        (-16385, true, false),
        (16384, false, false),
        (16385, false, true),
        (0, false, false),
        (i16::MIN, true, false),
        (i16::MAX, false, true),
    ];
    for &(value, left, right) in cases {
        let mut r = Rig::new(2, 60);
        let mut s = InputSnapshot::default();
        s.axis(pad::axis::LEFTX, value);
        r.step(&s);
        assert_eq!(r.input.is_pressed(LEFT), left, "LEFTX {value} -> LEFT");
        assert_eq!(r.input.is_pressed(RIGHT), right, "LEFTX {value} -> RIGHT");
    }
}

#[test]
fn axis_y_default_directions() {
    // Default bindings: LEFTY negative -> Up, positive -> Down.
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.axis(pad::axis::LEFTY, -20000);
    r.step(&s);
    assert!(r.input.is_pressed(UP));
    assert!(!r.input.is_pressed(DOWN));
    assert_eq!(r.input.dir4_value(), UP);
}

#[test]
fn axis_value_bounds() {
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.axis(pad::axis::TRIGGERRIGHT, 1234);
    r.step(&s);
    assert_eq!(r.input.axis_value(5), 1234);
    assert_eq!(r.input.axis_value(6), 0, "no axis 6");
    assert_eq!(r.input.axis_value(-1), 0);
}

// ---- directions ----------------------------------------------------------

fn dirs(r: &mut Rig, held: &[u16]) -> (i32, i32) {
    r.step(&keys(held));
    (r.input.dir4_value(), r.input.dir8_value())
}

#[test]
fn single_directions() {
    let mut r = Rig::new(2, 60);
    assert_eq!(dirs(&mut r, &[sc::LEFT]), (LEFT, LEFT));
    r.step(&none());
    assert_eq!(dirs(&mut r, &[sc::DOWN]), (DOWN, DOWN));
    r.step(&none());
    assert_eq!(dirs(&mut r, &[sc::RIGHT]), (RIGHT, RIGHT));
    r.step(&none());
    assert_eq!(dirs(&mut r, &[sc::UP]), (UP, UP));
    r.step(&none());
    assert_eq!(dirs(&mut r, &[]), (0, 0));
}

#[test]
fn dir8_diagonals() {
    // combos[4][4] (input.cpp:1173-1178).
    let cases: &[(&[u16], i32)] = &[
        (&[sc::DOWN, sc::LEFT], 1),
        (&[sc::DOWN, sc::RIGHT], 3),
        (&[sc::UP, sc::LEFT], 7),
        (&[sc::UP, sc::RIGHT], 9),
    ];
    for &(held, expected) in cases {
        let mut r = Rig::new(2, 60);
        let (_, d8) = dirs(&mut r, held);
        assert_eq!(d8, expected, "held {held:?}");
    }
}

#[test]
fn dir8_is_driven_by_first_pressed_cardinal_in_scan_order() {
    // updateDir8 walks dirs = {Down, Left, Right, Up} and stops at the first
    // pressed one, so Left+Right+Down is the Down-Left diagonal (1), not a
    // horizontal result (input.cpp:1171-1202).
    let mut r = Rig::new(2, 60);
    let (_, d8) = dirs(&mut r, &[sc::LEFT, sc::RIGHT, sc::DOWN]);
    assert_eq!(d8, 1);
}

#[test]
fn opposite_directions_cancel() {
    let mut r = Rig::new(2, 60);
    assert_eq!(dirs(&mut r, &[sc::LEFT, sc::RIGHT]), (0, 0));
    r.step(&none());
    assert_eq!(dirs(&mut r, &[sc::UP, sc::DOWN]), (0, 0));
}

#[test]
fn dead_combination_keeps_previous_dir4_for_later_resume() {
    // deadDirFlags (input.cpp:670): Left+Right gives dir4 0 but keeps
    // dir4Data.previous = Left (updateDir4 returns before touching it,
    // input.cpp:1134). Releasing Right then resumes Left.
    let mut r = Rig::new(2, 60);
    assert_eq!(dirs(&mut r, &[sc::LEFT]).0, LEFT);
    assert_eq!(dirs(&mut r, &[sc::LEFT, sc::RIGHT]).0, 0);
    assert_eq!(dirs(&mut r, &[sc::LEFT]).0, LEFT);
}

#[test]
fn dir4_previous_sticks_while_held_and_yields_to_another() {
    // Left held, then Down pressed: previous (Left) still pressed, and the
    // first pressed direction among its others (Down) wins (input.cpp:1140-1152).
    let mut r = Rig::new(2, 60);
    assert_eq!(dirs(&mut r, &[sc::LEFT]).0, LEFT);
    assert_eq!(dirs(&mut r, &[sc::LEFT, sc::DOWN]).0, DOWN);
    // Left released, Down kept: previous is now not pressed -> plain scan.
    assert_eq!(dirs(&mut r, &[sc::DOWN]).0, DOWN);
}

#[test]
fn dir4_previous_is_not_updated_when_sticky_branch_wins() {
    // Down held (previous = Down), then Left added: the sticky branch yields
    // Left but does NOT overwrite previous (input.cpp:1152-1154 return before
    // 1160-1161). Releasing Down then keeps Left via the scan.
    let mut r = Rig::new(2, 60);
    assert_eq!(dirs(&mut r, &[sc::DOWN]).0, DOWN);
    assert_eq!(dirs(&mut r, &[sc::DOWN, sc::LEFT]).0, LEFT);
    assert_eq!(dirs(&mut r, &[sc::LEFT]).0, LEFT);
}

#[test]
fn dir4_simultaneous_press_prefers_down_then_left_right_up() {
    // No previous: the first pressed in dirs order wins (Down, Left, Right, Up).
    let mut r = Rig::new(2, 60);
    assert_eq!(dirs(&mut r, &[sc::LEFT, sc::DOWN]).0, DOWN);
    r.step(&none());
    assert_eq!(dirs(&mut r, &[sc::RIGHT, sc::UP]).0, RIGHT);
    r.step(&none());
    assert_eq!(dirs(&mut r, &[sc::UP, sc::LEFT]).0, LEFT);
}

#[test]
fn dir4_ignores_dir8_partner_but_dir8_keeps_both() {
    // Down+Left held: dir4 keeps the sticky/first direction, dir8 is the diagonal.
    let mut r = Rig::new(2, 60);
    let (d4, d8) = dirs(&mut r, &[sc::DOWN, sc::LEFT]);
    assert_eq!(d4, DOWN);
    assert_eq!(d8, 1);
}

#[test]
fn dir4_pad_axis_drives_direction() {
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.axis(pad::axis::LEFTX, 30000);
    r.step(&s);
    assert_eq!(r.input.dir4_value(), RIGHT);
    assert_eq!(r.input.dir8_value(), RIGHT);
}

// ---- mouse / scroll / window --------------------------------------------

#[test]
fn mouse_position_and_window_and_scroll() {
    let mut r = Rig::new(2, 60);
    let s = InputSnapshot {
        mouse_x: 120,
        mouse_y: -3,
        mouse_in_window: 1,
        scroll_v: 2,
        ..InputSnapshot::default()
    };
    r.step(&s);
    assert_eq!(r.input.mouse_pos(), (120, -3));
    assert!(r.input.mouse_in_window());
    assert_eq!(r.input.scroll_v(), 2);
    r.step(&none());
    assert_eq!(r.input.scroll_v(), 0, "scroll is per update");
}

#[test]
fn mouse_mapping_plain_and_hires() {
    let mut r = Rig::new(2, 60);
    let s = InputSnapshot {
        mouse_x: 15,
        mouse_y: 10,
        ..InputSnapshot::default()
    };
    r.step(&s);
    let plain = MouseMapping {
        offset: (5, 0),
        ratio: (2.0, 1.0),
        hires: false,
        framebuffer_scale: 1.0,
    };
    assert_eq!(r.input.mouse_x(&plain), 20);
    assert_eq!(r.input.mouse_y(&plain), 10);
}

#[test]
fn mouse_mapping_truncates_then_rounds_half_away_from_zero() {
    // (raw - offset) * ratio is float, truncated to int (input.cpp:1461-1465);
    // with hires, lround(value / scale) rounds half away from zero.
    let mut r = Rig::new(2, 60);
    let s = InputSnapshot {
        mouse_x: 5,
        ..InputSnapshot::default()
    };
    r.step(&s);
    let hires = MouseMapping {
        offset: (0, 0),
        ratio: (1.5, 1.0),
        hires: true,
        framebuffer_scale: 2.0,
    };
    // 5 * 1.5 = 7.5 -> 7 (truncate); 7 / 2 = 3.5 -> lround -> 4
    assert_eq!(r.input.mouse_x(&hires), 4);
    let mut r2 = Rig::new(2, 60);
    r2.step(&InputSnapshot {
        mouse_x: -5,
        ..InputSnapshot::default()
    });
    // -5 * 1.5 = -7.5 -> -7; -7 / 2 = -3.5 -> lround -> -4
    assert_eq!(r2.input.mouse_x(&hires), -4);
}

#[test]
fn mouse_buttons_bindings() {
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.mouse_down(mouse::BUTTON_MIDDLE)
        .mouse_down(mouse::BUTTON_X2);
    r.step(&s);
    assert!(r.input.is_pressed(ButtonCode::MOUSE_MIDDLE.0));
    assert!(r.input.is_pressed(ButtonCode::MOUSE_X2.0));
    assert!(!r.input.is_pressed(ButtonCode::MOUSE_LEFT.0));
    assert!(r.input.key_state(0x4, true).pressed, "VK_MBUTTON");
}

// ---- bindings ------------------------------------------------------------

#[test]
fn set_bindings_skips_none_and_invalid_targets() {
    let mut r = Rig::with_bindings(
        2,
        60,
        &[
            BindingDesc::key(sc::Q, ButtonCode::NONE),
            BindingDesc {
                source: SourceDesc::Invalid,
                target: ButtonCode::B,
            },
            BindingDesc::key(sc::Q, ButtonCode::B),
        ],
    );
    r.step(&keys(&[sc::Q]));
    assert!(r.input.is_pressed(ButtonCode::B.0));
    assert_eq!(
        r.input.binding_sources(ButtonCode::B),
        vec![SourceDesc::Key(sc::Q)]
    );
}

#[test]
fn set_bindings_replaces_user_list_but_keeps_static_and_mouse() {
    let mut r = Rig::new(2, 60);
    r.input
        .set_bindings(&[BindingDesc::key(sc::Q, ButtonCode::X)]);
    // Old Z -> C binding is gone.
    r.step(&keys(&[sc::Z]));
    assert!(!r.input.is_pressed(ButtonCode::C.0));
    r.step(&none());
    // Static shift and mouse bindings are not affected.
    let mut s = InputSnapshot::default();
    s.mouse_down(mouse::BUTTON_LEFT);
    s.key_down(sc::LSHIFT);
    r.step(&s);
    assert!(r.input.is_pressed(ButtonCode::MOUSE_LEFT.0));
    assert!(r.input.is_pressed(ButtonCode::SHIFT.0));
}

#[test]
fn binding_sources_order_keys_then_pad_buttons_then_axes() {
    // getBindings (input.cpp:1284): kbBindings, ctrlBBindings, ctrlABindings.
    let r = Rig::with_bindings(
        2,
        60,
        &[
            BindingDesc::pad_axis(pad::axis::LEFTX, AxisDir::Negative, ButtonCode::LEFT),
            BindingDesc::pad_button(pad::button::DPAD_LEFT, ButtonCode::LEFT),
            BindingDesc::key(sc::LEFT, ButtonCode::LEFT),
        ],
    );
    assert_eq!(
        r.input.binding_sources(ButtonCode::LEFT),
        vec![
            SourceDesc::Key(sc::LEFT),
            SourceDesc::ControllerButton(pad::button::DPAD_LEFT),
            SourceDesc::ControllerAxis {
                axis: pad::axis::LEFTX,
                dir: AxisDir::Negative,
            },
        ]
    );
}

#[test]
fn default_pad_and_key_bindings_produce_expected_targets() {
    let r = Rig::new(1, 40);
    assert_eq!(
        r.input.binding_sources(ButtonCode::A),
        vec![
            SourceDesc::Key(sc::LSHIFT),
            SourceDesc::Key(sc::Z),
            SourceDesc::ControllerButton(pad::button::X),
        ]
    );
}

#[test]
fn out_of_range_source_never_activates() {
    let mut r = Rig::with_bindings(2, 60, &[BindingDesc::pad_button(20, ButtonCode::A)]);
    let mut s = InputSnapshot::default();
    s.pad_down(20);
    r.step(&s);
    // TOUCHPAD (20) is in range; a 21 would be out of range and must not fire.
    assert!(r.input.is_pressed(ButtonCode::A.0));
    let mut r2 = Rig::with_bindings(2, 60, &[BindingDesc::pad_button(21, ButtonCode::A)]);
    let mut s2 = InputSnapshot::default();
    s2.pad_buttons[21] = 1;
    r2.step(&s2);
    assert!(!r2.input.is_pressed(ButtonCode::A.0));
}

#[test]
fn snapshot_non_zero_means_down() {
    let mut r = Rig::new(2, 60);
    let mut s = InputSnapshot::default();
    s.keys[usize::from(sc::Z)] = 0x7f;
    r.step(&s);
    assert!(r.input.is_triggered(ButtonCode::C.0));
}
