//! The RGSS `Input` module: per-frame button state, key repeat, directions.
//!
//! This is a port of `InputPrivate` and `Input` in
//! `runtime/mkxp-z/src/input/input.cpp`. Every method's doc names the C++
//! function it mirrors. Differences are limited to what the caller supplies:
//!
//! * the clock is an explicit `now` (seconds) instead of `shState->runTime()`;
//! * the keyboard, pad and mouse come from one [`InputSnapshot`] instead of
//!   the live `EventThread` state (the C++ reads the live state at several
//!   points within one `update`; the port reads each value once, which is the
//!   snapshot the C++ already captures for keys);
//! * the binding list is installed through [`Input::set_bindings`]; the C++
//!   message-queue poll (`checkBindingChange`) is the caller's job.

use crate::button::{BUTTON_CODE_COUNT, ButtonCode, state_index};
use crate::codes::pad::{AXIS_COUNT, BUTTON_COUNT};
use crate::keybindings::{AxisDir, BindingDesc, JAXIS_THRESHOLD, STATIC_KEY_BINDINGS, SourceDesc};
use crate::scancode::{self, NUM_SCANCODES};
use crate::snapshot::{InputSnapshot, PAD_AXIS_SLOTS};
use crate::vkey::vk_to_scancode_or_unknown;

/// `ButtonState` (input.cpp): the four edge flags of one logical button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ButtonState {
    pub pressed: bool,
    pub triggered: bool,
    pub repeated: bool,
    pub released: bool,
}

impl ButtonState {
    /// Bit set used by the C ABI: pressed=1, triggered=2, repeated=4, released=8.
    pub fn flags(self) -> u8 {
        u8::from(self.pressed)
            | (u8::from(self.triggered) << 1)
            | (u8::from(self.repeated) << 2)
            | (u8::from(self.released) << 3)
    }
}

/// Where a live binding reads from. `Mouse` covers the built-in
/// `msBindings` (`MsBinding` in input.cpp), which are not user-rebindable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Key(u16),
    Pad(u8),
    Axis(u8, AxisDir),
    Mouse(u8),
}

/// `Binding` (input.cpp): one source feeding one logical button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    source: Source,
    target: ButtonCode,
}

/// Mouse-to-game coordinate mapping used by `Input::mouseX` / `mouseY`
/// (input.cpp). Values come from the render thread's `rtData` and config.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseMapping {
    /// `rtData.screenOffset` (x, y).
    pub offset: (i32, i32),
    /// `rtData.sizeResoRatio` (x, y), `Vec2` of floats.
    pub ratio: (f32, f32),
    /// `config.enableHires`.
    pub hires: bool,
    /// `config.framebufferScalingFactor`, used only when `hires`.
    pub framebuffer_scale: f64,
}

impl Default for MouseMapping {
    fn default() -> Self {
        Self {
            offset: (0, 0),
            ratio: (1.0, 1.0),
            hires: false,
            framebuffer_scale: 1.0,
        }
    }
}

/// `dirs[]` in input.cpp: the four direction codes in scan order.
const DIRS: [ButtonCode; 4] = [
    ButtonCode::DOWN,
    ButtonCode::LEFT,
    ButtonCode::RIGHT,
    ButtonCode::UP,
];

/// `otherDirs[4][3]` in input.cpp: the three directions other than each one.
const OTHER_DIRS: [[ButtonCode; 3]; 4] = [
    [ButtonCode::LEFT, ButtonCode::RIGHT, ButtonCode::UP], // Down
    [ButtonCode::DOWN, ButtonCode::UP, ButtonCode::RIGHT], // Left
    [ButtonCode::DOWN, ButtonCode::UP, ButtonCode::LEFT],  // Right
    [ButtonCode::LEFT, ButtonCode::RIGHT, ButtonCode::DOWN], // Up
];

/// `dirFlags` bits: `1 << Input::Down` etc. (input.cpp, `updateDir4`).
const fn dir_flag(code: ButtonCode) -> u32 {
    1u32 << (code.0 as u32)
}

/// `deadDirFlags` (input.cpp): Down+Up and Left+Right pressed together give
/// no direction (vertical or horizontal cancel).
const DEAD_DIR_FLAGS: [u32; 2] = [
    dir_flag(ButtonCode::DOWN) | dir_flag(ButtonCode::UP),
    dir_flag(ButtonCode::LEFT) | dir_flag(ButtonCode::RIGHT),
];

/// `combos[4][4]` in `updateDir8` (input.cpp): the 8-way value for a pair of
/// cardinal directions, indexed by `dir_index(first)` and `dir_index(second)`.
/// Opposite pairs map to 0 (no direction).
const COMBOS: [[i32; 4]; 4] = [
    [2, 1, 3, 0], // Down
    [1, 4, 0, 7], // Left
    [3, 0, 6, 9], // Right
    [0, 7, 9, 8], // Up
];

/// `(dir / 2) - 1` from input.cpp: index into `OTHER_DIRS` / `COMBOS`.
/// Only meaningful for the four direction codes.
fn dir_index(code: ButtonCode) -> usize {
    usize::try_from(code.0 / 2 - 1).unwrap_or(0)
}

/// Repeat threshold test shared by all four repeat paths
/// (`repeatCount >= repeatStart && ((repeatCount+1) % repeatDelay) == 0`).
/// `wrapping_add` matches the C++ `unsigned int` arithmetic; a zero delay
/// (impossible after `recalc_repeat` with a non-zero fps) never repeats instead
/// of dividing by zero.
fn repeat_hit(count: u32, start: u32, delay: u32) -> bool {
    count >= start && delay != 0 && count.wrapping_add(1).is_multiple_of(delay)
}

/// The RGSS input state machine (`InputPrivate` + `Input` in input.cpp).
pub struct Input {
    rgss_version: u32,

    /// Poll groups in the order `InputPrivate::bindings` is built:
    /// static keys, mouse, user keys, pad axes, pad buttons.
    static_bindings: Vec<Binding>,
    mouse_bindings: Vec<Binding>,
    key_bindings: Vec<Binding>,
    axis_bindings: Vec<Binding>,
    pad_bindings: Vec<Binding>,

    /// `states` / `statesOld`: per logical button, this and the previous frame.
    states: [ButtonState; BUTTON_CODE_COUNT],
    states_old: [ButtonState; BUTTON_CODE_COUNT],

    /// `rawStates` / `rawStatesOld`: keyboard by scancode, this and previous frame.
    keys: [bool; NUM_SCANCODES],
    keys_old: [bool; NUM_SCANCODES],

    /// `rawButtonStates` / `rawButtonStatesOld`.
    pads: [bool; BUTTON_COUNT],
    pads_old: [bool; BUTTON_COUNT],

    /// `axisStateArray` (`rawAxes()`).
    axes: [i16; PAD_AXIS_SLOTS],

    /// `mousePos` and `mouseInWindow`.
    mouse_pos: (i32, i32),
    mouse_in_window: bool,

    /// `vScrollDistance`.
    v_scroll: i32,

    /// `repeating`, `repeatCount`, `repeatTime` (logical buttons).
    repeating: ButtonCode,
    repeat_count: u32,
    repeat_time: f64,

    /// `rawRepeating` (-1 = none), `rawRepeatCount`, `rawRepeatTime`.
    raw_repeating: i32,
    raw_repeat_count: u32,
    raw_repeat_time: f64,

    /// `buttonRepeating` (-1 = none), `buttonRepeatCount`, `buttonRepeatTime`.
    pad_repeating: i32,
    pad_repeat_count: u32,
    pad_repeat_time: f64,

    /// `repeatStart` / `repeatDelay` in frames (from `recalcRepeatTime`).
    repeat_start: u32,
    repeat_delay: u32,

    /// `last_update` in seconds.
    last_update: f64,

    /// `dir4Data.active` / `dir4Data.previous`.
    dir4_active: ButtonCode,
    dir4_previous: ButtonCode,

    /// `dir8Data.active`.
    dir8_active: i32,
}

impl Input {
    /// `InputPrivate::InputPrivate` + `Input::Input`: constructs with the
    /// static keyboard and mouse bindings and no user bindings.
    ///
    /// `fps == 0` selects the RGSS default (60 for RGSS2/3, 40 for RGSS1), as
    /// the constructor does when `config.fixedFramerate` is 0.
    pub fn new(rgss_version: u32, fps: u32) -> Self {
        let fps = match fps {
            0 if rgss_version >= 2 => 60,
            0 => 40,
            n => n,
        };
        let mut input = Self {
            rgss_version,
            static_bindings: STATIC_KEY_BINDINGS.iter().map(Binding::from_desc).collect(),
            mouse_bindings: mouse_bindings(),
            key_bindings: Vec::new(),
            axis_bindings: Vec::new(),
            pad_bindings: Vec::new(),
            states: [ButtonState::default(); BUTTON_CODE_COUNT],
            states_old: [ButtonState::default(); BUTTON_CODE_COUNT],
            keys: [false; NUM_SCANCODES],
            keys_old: [false; NUM_SCANCODES],
            pads: [false; BUTTON_COUNT],
            pads_old: [false; BUTTON_COUNT],
            axes: [0; PAD_AXIS_SLOTS],
            mouse_pos: (0, 0),
            mouse_in_window: false,
            v_scroll: 0,
            repeating: ButtonCode::NONE,
            repeat_count: 0,
            repeat_time: 0.0,
            // The C++ leaves these uninitialised; -1 is the "none" value its
            // update loops write, so it is the only sensible start.
            raw_repeating: -1,
            raw_repeat_count: 0,
            raw_repeat_time: 0.0,
            pad_repeating: -1,
            pad_repeat_count: 0,
            pad_repeat_time: 0.0,
            repeat_start: 0,
            repeat_delay: 0,
            last_update: 0.0,
            dir4_active: ButtonCode::NONE,
            dir4_previous: ButtonCode::NONE,
            dir8_active: 0,
        };
        input.recalc_repeat(fps);
        input
    }

    /// `InputPrivate::recalcRepeatTime` / `Input::recalcRepeat`.
    ///
    /// Frame length is computed in single precision (`1.f / fps` in the C++),
    /// then widened, and the thresholds are `ceil(seconds / frame)`. A zero
    /// fps leaves the values unchanged (the C++ returns early to avoid a
    /// divide by zero).
    pub fn recalc_repeat(&mut self, fps: u32) {
        if fps == 0 {
            return;
        }
        let frame_secs = f64::from(1.0_f32 / fps as f32);
        let start = if self.rgss_version >= 2 { 0.375 } else { 0.400 };
        let delay = 0.100;
        self.repeat_start = (start / frame_secs).ceil() as u32;
        self.repeat_delay = (delay / frame_secs).ceil() as u32;
    }

    /// `Input::getDelta`: seconds since the previous `update`.
    pub fn delta(&self, now: f64) -> f64 {
        now - self.last_update
    }

    /// `InputPrivate::applyBindingDesc`: replaces the user bindings.
    ///
    /// Entries whose target is `NONE` or whose source is `Invalid` are skipped,
    /// as in the C++. Sources are not range-checked here (the C ABI does that):
    /// an out-of-range scancode, pad button or axis never reports as active.
    pub fn set_bindings(&mut self, descs: &[BindingDesc]) {
        self.key_bindings.clear();
        self.axis_bindings.clear();
        self.pad_bindings.clear();
        for desc in descs {
            if desc.target == ButtonCode::NONE {
                continue;
            }
            let binding = Binding::from_desc(desc);
            match desc.source {
                SourceDesc::Invalid => {}
                SourceDesc::Key(_) => self.key_bindings.push(binding),
                SourceDesc::ControllerAxis { .. } => self.axis_bindings.push(binding),
                SourceDesc::ControllerButton(_) => self.pad_bindings.push(binding),
            }
        }
    }

    /// `Input::update`: advances one frame from `snap` at time `now` seconds.
    pub fn update(&mut self, snap: &InputSnapshot, now: f64) {
        // swapBuffers() + clearBuffer() (input.cpp, Input::update). Current
        // becomes previous; the new current frame is then overwritten below.
        self.states_old = self.states;
        self.states = [ButtonState::default(); BUTTON_CODE_COUNT];
        self.keys_old = self.keys;
        self.pads_old = self.pads;

        // captureFrameKeys() + the memcpy in updateRaw / updateControllerRaw.
        for (dst, &src) in self.keys.iter_mut().zip(snap.keys.iter()) {
            *dst = src != 0;
        }
        for (dst, &src) in self.pads.iter_mut().zip(snap.pad_buttons.iter()) {
            *dst = src != 0;
        }
        self.axes = snap.pad_axes;

        // pollBindings(repeatCand)
        let mut repeat_cand = ButtonCode::NONE;
        self.poll_bindings(snap, &mut repeat_cand);

        // updateRaw(), updateControllerRaw()
        self.update_raw(now);
        self.update_pad_raw(now);

        // Mouse position and scroll (input.cpp, update: "Record mouse positions"
        // and "Fetch new cumulative scroll distance").
        self.mouse_pos = (snap.mouse_x, snap.mouse_y);
        self.mouse_in_window = snap.mouse_in_window != 0;
        self.v_scroll = snap.scroll_v;

        // "Check for new repeating key"
        if repeat_cand != ButtonCode::NONE && repeat_cand != self.repeating {
            self.repeating = repeat_cand;
            self.repeat_count = 0;
            self.repeat_time = now;
            self.states[state_index(repeat_cand.0)].repeated = true;
            self.last_update = now;
            return;
        }

        // "Check if repeating key is still pressed"
        let slot = state_index(self.repeating.0);
        if self.states[slot].pressed {
            self.repeat_count = self.repeat_count.wrapping_add(1);
            let repeated = repeat_hit(self.repeat_count, self.repeat_start, self.repeat_delay);
            self.states[slot].repeated |= repeated;
            self.last_update = now;
            return;
        }

        self.repeating = ButtonCode::NONE;
        self.last_update = now;
    }

    /// Poll groups in C++ order: static, mouse, user keys, pad axes, pad buttons.
    fn poll_bindings(&mut self, snap: &InputSnapshot, repeat_cand: &mut ButtonCode) {
        for group in 0..5 {
            for index in 0..self.group(group).len() {
                let binding = self.group(group)[index];
                self.poll_binding(binding, snap, repeat_cand);
            }
        }

        // Released edge: after every binding ran, a button that is no longer
        // pressed but was last frame becomes released (input.cpp, pollBindings).
        for group in 0..5 {
            for index in 0..self.group(group).len() {
                let slot = state_index(self.group(group)[index].target.0);
                if !self.states[slot].pressed && self.states_old[slot].pressed {
                    self.states[slot].released = true;
                }
            }
        }

        self.update_dir4();
        self.update_dir8();
    }

    fn group(&self, group: usize) -> &Vec<Binding> {
        match group {
            0 => &self.static_bindings,
            1 => &self.mouse_bindings,
            2 => &self.key_bindings,
            3 => &self.axis_bindings,
            _ => &self.pad_bindings,
        }
    }

    /// `InputPrivate::pollBindingPriv`.
    fn poll_binding(
        &mut self,
        binding: Binding,
        snap: &InputSnapshot,
        repeat_cand: &mut ButtonCode,
    ) {
        if !self.source_active(binding.source, snap) {
            return;
        }
        if binding.target == ButtonCode::NONE {
            return;
        }

        let slot = state_index(binding.target.0);
        let old_pressed = self.states_old[slot].pressed;
        self.states[slot].pressed = true;

        // Must have been released before to trigger.
        if !old_pressed {
            self.states[slot].triggered = true;
        }

        // Unbound keys don't create/break repeat; only the first candidate counts.
        if *repeat_cand != ButtonCode::NONE {
            return;
        }

        // Every source is repeatable in the C++ (`sourceRepeatable()` returns
        // true for all binding kinds, input.cpp), so the "unrepeatable breaks
        // the current repeat" branch is unreachable and not ported.
        if self.repeating != binding.target && !old_pressed {
            *repeat_cand = binding.target;
        }
    }

    /// `Binding::sourceActive` for each binding kind (input.cpp).
    fn source_active(&self, source: Source, snap: &InputSnapshot) -> bool {
        match source {
            Source::Key(scan) => {
                // KbBinding::sourceActive: aliases for the two shift and enter keys.
                let key = |s: u16| self.keys.get(usize::from(s)).copied().unwrap_or(false);
                match scan {
                    scancode::LSHIFT => key(scancode::LSHIFT) || key(scancode::RSHIFT),
                    scancode::RETURN => key(scancode::RETURN) || key(scancode::KP_ENTER),
                    other => key(other),
                }
            }
            Source::Pad(button) => self.pads.get(usize::from(button)).copied().unwrap_or(false),
            Source::Axis(axis, dir) => {
                // CtrlAxisBinding::sourceActive: strict comparison against
                // +-JAXIS_THRESHOLD (keybindings.h), so exactly 0x4000 is inactive.
                let Some(&value) = self.axes.get(usize::from(axis)) else {
                    return false;
                };
                let value = i32::from(value);
                match dir {
                    AxisDir::Negative => value < -JAXIS_THRESHOLD,
                    AxisDir::Positive => value > JAXIS_THRESHOLD,
                }
            }
            // MsBinding::sourceActive reads mouseState.buttons[index].
            Source::Mouse(index) => snap
                .mouse_buttons
                .get(usize::from(index))
                .is_some_and(|&b| b != 0),
        }
    }

    /// `InputPrivate::updateRaw`: keyboard repeat tracking. The lowest
    /// scancode held in both frames becomes the repeating key.
    fn update_raw(&mut self, now: f64) {
        for scan in 0..NUM_SCANCODES {
            if self.keys[scan] && self.keys_old[scan] {
                let scan = scan as i32;
                if self.raw_repeating == scan {
                    self.raw_repeat_count = self.raw_repeat_count.wrapping_add(1);
                } else {
                    self.raw_repeat_count = 0;
                    self.raw_repeat_time = now;
                    self.raw_repeating = scan;
                }
                return;
            }
        }
        self.raw_repeating = -1;
    }

    /// `InputPrivate::updateControllerRaw`: pad-button repeat tracking.
    fn update_pad_raw(&mut self, now: f64) {
        for button in 0..BUTTON_COUNT {
            if self.pads[button] && self.pads_old[button] {
                let button = button as i32;
                if self.pad_repeating == button {
                    self.pad_repeat_count = self.pad_repeat_count.wrapping_add(1);
                } else {
                    self.pad_repeat_count = 0;
                    self.pad_repeat_time = now;
                    self.pad_repeating = button;
                }
                return;
            }
        }
        self.pad_repeating = -1;
    }

    /// `InputPrivate::updateDir4`: 4-way direction with "previous" stickiness.
    fn update_dir4(&mut self) {
        let mut flag = 0u32;
        for &dir in &DIRS {
            if self.pressed(dir) {
                flag |= dir_flag(dir);
            }
        }

        // Dead combinations clear the direction but keep `previous`.
        if DEAD_DIR_FLAGS.contains(&flag) {
            self.dir4_active = ButtonCode::NONE;
            return;
        }

        // Keep the previous direction while it is held, switching to another
        // held direction if there is one.
        if self.dir4_previous != ButtonCode::NONE && self.pressed(self.dir4_previous) {
            for &other in &OTHER_DIRS[dir_index(self.dir4_previous)] {
                if self.pressed(other) {
                    self.dir4_active = other;
                    return;
                }
            }
        }

        for &dir in &DIRS {
            if self.pressed(dir) {
                self.dir4_active = dir;
                self.dir4_previous = dir;
                return;
            }
        }

        self.dir4_active = ButtonCode::NONE;
        self.dir4_previous = ButtonCode::NONE;
    }

    /// `InputPrivate::updateDir8`: only the first pressed cardinal in
    /// `DIRS` order is examined, together with its partners; the result is
    /// that direction or a diagonal (`COMBOS`).
    fn update_dir8(&mut self) {
        self.dir8_active = 0;
        for (i, &one) in DIRS.iter().enumerate() {
            if !self.pressed(one) {
                continue;
            }
            for &other in &OTHER_DIRS[i] {
                if !self.pressed(other) {
                    continue;
                }
                self.dir8_active = COMBOS[dir_index(one)][dir_index(other)];
                return;
            }
            self.dir8_active = one.0;
            return;
        }
    }

    fn pressed(&self, code: ButtonCode) -> bool {
        self.states[state_index(code.0)].pressed
    }

    fn state_of(&self, code: ButtonCode) -> ButtonState {
        self.states[state_index(code.0)]
    }

    // ---- queries ---------------------------------------------------------

    /// `Input::isPressed` / `isTriggered` / `isRepeated` / `isReleased` all read
    /// `getStateCheck(button)`: out-of-range codes use slot 0 (never set).
    pub fn button_state(&self, button: i32) -> ButtonState {
        self.states[state_index(button)]
    }

    pub fn is_pressed(&self, button: i32) -> bool {
        self.button_state(button).pressed
    }

    pub fn is_triggered(&self, button: i32) -> bool {
        self.button_state(button).triggered
    }

    pub fn is_repeated(&self, button: i32) -> bool {
        self.button_state(button).repeated
    }

    pub fn is_released(&self, button: i32) -> bool {
        self.button_state(button).released
    }

    /// `Input::count`. Quirk kept: `count(0)` (`Input::None`) returns the last
    /// `repeatCount` while nothing repeats, because `repeating` is 0 then and
    /// the C++ never resets `repeatCount` on release.
    pub fn count(&self, button: i32) -> u32 {
        if button != self.repeating.0 {
            return 0;
        }
        self.repeat_count
    }

    /// `Input::repeatTime`. Same `button == 0` quirk as [`Input::count`].
    pub fn repeat_time(&self, button: i32, now: f64) -> f64 {
        if button != self.repeating.0 {
            return 0.0;
        }
        now - self.repeat_time
    }

    /// `InputPrivate::getStateRaw` (behind `isPressedEx` / `isTriggeredEx` /
    /// `isRepeatedEx` / `isReleasedEx`).
    ///
    /// With `use_vkey`, `code` is a Windows virtual key; the modifiers and mouse
    /// VKs (0x10/0x11/0x12, 0x1/0x2/0x4) read the logical button states, and
    /// other VKs map through `vKeyToScancode`. Unmapped VKs resolve to scancode
    /// 0 (`scancode::UNKNOWN`), exactly like the C++ `operator[]`.
    /// Without `use_vkey`, `code` is a scancode.
    pub fn key_state(&self, code: i32, use_vkey: bool) -> ButtonState {
        let mut scan = if use_vkey { -1 } else { code };
        if scan < 0 {
            // Special VK codes (input.cpp, getStateRaw switch).
            match code {
                0x10 => return self.state_of(ButtonCode::SHIFT),
                0x11 => return self.state_of(ButtonCode::CTRL),
                0x12 => return self.state_of(ButtonCode::ALT),
                0x1 => return self.state_of(ButtonCode::MOUSE_LEFT),
                0x2 => return self.state_of(ButtonCode::MOUSE_RIGHT),
                0x4 => return self.state_of(ButtonCode::MOUSE_MIDDLE),
                _ => scan = vk_to_scancode_or_unknown(code),
            }
        }

        // Out-of-range scancodes read past the C++ array (undefined); treated
        // as never pressed here.
        let Ok(index) = usize::try_from(scan) else {
            return ButtonState::default();
        };
        let Some(&now_down) = self.keys.get(index) else {
            return ButtonState::default();
        };
        let was_down = self.keys_old[index];
        let repeating = self.raw_repeating == scan;
        ButtonState {
            pressed: now_down,
            triggered: now_down && !was_down,
            released: !now_down && was_down,
            repeated: repeating
                && repeat_hit(self.raw_repeat_count, self.repeat_start, self.repeat_delay),
        }
    }

    /// `Input::repeatcount`. Note `repeatcount(-1, false)` returns the stale
    /// `rawRepeatCount` when nothing repeats: `-1` equals `rawRepeating`'s
    /// "none" value (input.cpp, `repeatcount`). Kept on purpose.
    pub fn key_repeat_count(&self, code: i32, use_vkey: bool) -> u32 {
        if self.raw_key_for(code, use_vkey) != self.raw_repeating {
            return 0;
        }
        self.raw_repeat_count
    }

    /// `Input::repeatTimeEx`. Same `-1` quirk as [`Input::key_repeat_count`].
    pub fn key_repeat_time(&self, code: i32, use_vkey: bool, now: f64) -> f64 {
        if self.raw_key_for(code, use_vkey) != self.raw_repeating {
            return 0.0;
        }
        now - self.raw_repeat_time
    }

    /// The scancode `repeatcount` / `repeatTimeEx` compare against. Unlike
    /// [`Input::key_state`] there is no 0x10..0x12 special case here: the C++
    /// `repeatcount` only does the `vKeyToScancode` lookup.
    fn raw_key_for(&self, code: i32, use_vkey: bool) -> i32 {
        if use_vkey {
            vk_to_scancode_or_unknown(code)
        } else {
            code
        }
    }

    /// `Input::controllerIsPressedEx` and friends (`getControllerButtonState`).
    /// Pad buttons outside `0..21` are never pressed (the C++ reads adjacent
    /// memory there). `repeated` is still computed as the C++ does, so it
    /// cannot be set for those codes either.
    pub fn pad_state(&self, button: i32) -> ButtonState {
        let index = usize::try_from(button).ok().filter(|&i| i < BUTTON_COUNT);
        let (now_down, was_down) = match index {
            Some(i) => (self.pads[i], self.pads_old[i]),
            None => (false, false),
        };
        ButtonState {
            pressed: now_down,
            triggered: now_down && !was_down,
            released: !now_down && was_down,
            repeated: self.pad_repeating == button
                && repeat_hit(self.pad_repeat_count, self.repeat_start, self.repeat_delay),
        }
    }

    /// `Input::controllerRepeatcount`.
    pub fn pad_repeat_count(&self, button: i32) -> u32 {
        if button != self.pad_repeating {
            return 0;
        }
        self.pad_repeat_count
    }

    /// `Input::controllerRepeatTimeEx`.
    pub fn pad_repeat_time(&self, button: i32, now: f64) -> f64 {
        if button != self.pad_repeating {
            return 0.0;
        }
        now - self.pad_repeat_time
    }

    /// `Input::getControllerAxisValue`: 0 outside `0..6`.
    pub fn axis_value(&self, axis: i32) -> i16 {
        usize::try_from(axis)
            .ok()
            .filter(|&i| i < AXIS_COUNT)
            .map_or(0, |i| self.axes[i])
    }

    /// `Input::dir4Value`.
    pub fn dir4_value(&self) -> i32 {
        self.dir4_active.0
    }

    /// `Input::dir8Value`.
    pub fn dir8_value(&self) -> i32 {
        self.dir8_active
    }

    /// `Input::scrollV`.
    pub fn scroll_v(&self) -> i32 {
        self.v_scroll
    }

    /// `Input::mouseInWindow`.
    pub fn mouse_in_window(&self) -> bool {
        self.mouse_in_window
    }

    /// Raw mouse position as recorded by the last update.
    pub fn mouse_pos(&self) -> (i32, i32) {
        self.mouse_pos
    }

    /// `Input::mouseX` / `mouseY` (input.cpp): the window position mapped to
    /// game pixels. The float-to-int conversion truncates toward zero, as the
    /// C++ `int = int * float` does.
    pub fn mouse_x(&self, mapping: &MouseMapping) -> i32 {
        map_mouse_axis(self.mouse_pos.0, mapping.offset.0, mapping.ratio.0, mapping)
    }

    pub fn mouse_y(&self, mapping: &MouseMapping) -> i32 {
        map_mouse_axis(self.mouse_pos.1, mapping.offset.1, mapping.ratio.1, mapping)
    }

    /// `Input::getBindings` as pure data: user sources for `button`, in the
    /// order the C++ emits them (keys, then pad buttons, then pad axes). The
    /// C++ formats them as the scancode's name, `CBUTTON<n>` and `CAXIS<n>`;
    /// the axis direction is dropped there too.
    pub fn binding_sources(&self, button: ButtonCode) -> Vec<SourceDesc> {
        let mut out = Vec::new();
        for b in self.key_bindings.iter().filter(|b| b.target == button) {
            if let Source::Key(scan) = b.source {
                out.push(SourceDesc::Key(scan));
            }
        }
        for b in self.pad_bindings.iter().filter(|b| b.target == button) {
            if let Source::Pad(index) = b.source {
                out.push(SourceDesc::ControllerButton(index));
            }
        }
        for b in self.axis_bindings.iter().filter(|b| b.target == button) {
            if let Source::Axis(axis, dir) = b.source {
                out.push(SourceDesc::ControllerAxis { axis, dir });
            }
        }
        out
    }
}

pub(crate) fn map_mouse_axis(raw: i32, offset: i32, ratio: f32, mapping: &MouseMapping) -> i32 {
    // int hiresResult = (pos - offset) * ratio;  (int * float, truncated)
    let hires_result = (raw.wrapping_sub(offset) as f32 * ratio) as i32;
    if mapping.hires {
        // lround(hiresResult / framebufferScalingFactor): half away from zero.
        (f64::from(hires_result) / mapping.framebuffer_scale).round() as i32
    } else {
        hires_result
    }
}

/// `initMsBindings` (input.cpp): left, middle, right, X1, X2 in that order.
fn mouse_bindings() -> Vec<Binding> {
    use crate::codes::mouse;
    [
        (mouse::BUTTON_LEFT, ButtonCode::MOUSE_LEFT),
        (mouse::BUTTON_MIDDLE, ButtonCode::MOUSE_MIDDLE),
        (mouse::BUTTON_RIGHT, ButtonCode::MOUSE_RIGHT),
        (mouse::BUTTON_X1, ButtonCode::MOUSE_X1),
        (mouse::BUTTON_X2, ButtonCode::MOUSE_X2),
    ]
    .into_iter()
    .map(|(index, target)| Binding {
        source: Source::Mouse(index),
        target,
    })
    .collect()
}

impl Binding {
    fn from_desc(desc: &BindingDesc) -> Self {
        let source = match desc.source {
            SourceDesc::Key(s) => Source::Key(s),
            SourceDesc::ControllerButton(b) => Source::Pad(b),
            SourceDesc::ControllerAxis { axis, dir } => Source::Axis(axis, dir),
            // Filtered out by set_bindings; kept total for the static list.
            SourceDesc::Invalid => Source::Key(scancode::UNKNOWN),
        };
        Self {
            source,
            target: desc.target,
        }
    }
}
