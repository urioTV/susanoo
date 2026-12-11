//! RGSS `Graphics`: frame clock, geometry, brightness and the freeze /
//! transition / fade state, ported from `display/graphics.cpp`.
//!
//! The C++ facade keeps what belongs to the engine's thread plumbing — window
//! messages, shutdown and reset flags, the scene tree, locks, disposables and
//! movie playback. It asks this module for every value and step; no graphics
//! algorithm stays in C++. Every entry point is panic-safe.

use std::{
    collections::VecDeque,
    ffi::{CString, c_char, c_int},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// `DEF_FRAMERATE`.
const DEF_FRAMERATE: i32 = 40;

/// How many presentations fast-forward may skip in a row.
///
/// The frame budget of a fast-forwarded frame (`tpf`) is what a step of the
/// game is given; a frame shown costs the display's own time on top of it, so
/// past the display's rate the multiplier is spent on steps the player never
/// sees and the game is slower than it asked for. Skipping the *presentation*
/// of such a frame (the step itself always runs) puts the budget back in the
/// game — but a device that cannot keep up with the multiplier would then skip
/// every frame and show a frozen picture: this floor presents one frame in
/// thirteen, so the game stays visible at its own step rate.
const SKIP_FLOOR: u32 = 12;
/// `DEF_SCREEN_W` / `DEF_SCREEN_H`.
const DEF_SCREEN: [i32; 2] = [640, 480];
/// The average FPS ring keeps at most this many samples (as `updateAvgFPS`).
const AVG_SAMPLES: usize = 41;

/// `MkxpzGraphicsOp` from the old host ABI.
pub mod op {
    pub const CREATE: i32 = 0;
    pub const STATE: i32 = 1;
    pub const SET_FRAME_RATE: i32 = 2;
    pub const SET_BRIGHTNESS: i32 = 3;
    pub const SET_FRAMESKIP: i32 = 4;
    pub const SET_FIXED_ASPECT: i32 = 5;
    pub const SET_SMOOTH_SCALING: i32 = 6;
    pub const SET_INTEGER_SCALING: i32 = 7;
    pub const SET_LAST_MILE: i32 = 8;
    pub const SET_THREADSAFE: i32 = 9;
    pub const SET_SCALE: i32 = 10;
    pub const RESET: i32 = 11;
    pub const FRAME_RESET: i32 = 12;
    pub const AVERAGE_FPS: i32 = 13;
    pub const AVG_SAMPLE: i32 = 14;
    pub const APPLY_SPEED: i32 = 15;
    pub const DELAY: i32 = 16;
    pub const FRAME_DONE: i32 = 17;
    pub const FRAME_SKIP_REQUIRED: i32 = 18;
    pub const RESET_ADJUST: i32 = 19;
    pub const WINDOW_RESIZED: i32 = 20;
    pub const SET_LAYOUT: i32 = 21;
    pub const RESIZE_SCREEN: i32 = 22;
    pub const FREEZE: i32 = 23;
    pub const TRANSITION_BEGIN: i32 = 24;
    pub const TRANSITION_STEP: i32 = 25;
    pub const TRANSITION_END: i32 = 26;
    pub const FADE_STEP: i32 = 27;
    pub const SET_LAST_UPDATE: i32 = 28;
    pub const GET_DELTA: i32 = 29;
    pub const RESIZE_WINDOW_CHECK: i32 = 30;
    pub const SCALE: i32 = 31;
    pub const SET_FRAME_COUNT: i32 = 32;
    pub const FADE_BEGIN: i32 = 33;
    /// The integer frame rate `Input#recalc_repeat` wants: the average frame
    /// rate rounded to a multiple of two, floored.
    pub const REPEAT_FPS: i32 = 34;
    /// A display size the engine read from the OS, divided by the backing
    /// scale: a = width, b = height, values[0] = the scale.
    pub const DISPLAY_SIZE: i32 = 35;
    /// What `Graphics.update` does with this frame: a `frame_step` value.
    pub const UPDATE_STEP: i32 = 36;
    /// The screen's dim over the finished picture: values[0] = 1 when it
    /// dims, values[1] = the alpha of its flat quad (the engine's float).
    pub const SCREEN_DIM: i32 = 37;
}

/// `MKXPZ_FRAME_*`: what `Graphics.update` does with a frame.
pub mod frame_step {
    /// Frozen: nothing is stepped or drawn.
    pub const FROZEN: i32 = 0;
    /// A late frame skipped: its delay and count are already done.
    pub const SKIPPED: i32 = 1;
    /// The frame is drawn.
    pub const DRAW: i32 = 2;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Request {
    pub op: i32,
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub d: i32,
    pub e: i32,
    pub values: [f64; 8],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Reply {
    pub values: [f64; 32],
    pub flags: i32,
}
impl Default for Reply {
    fn default() -> Self {
        Self {
            values: [0.0; 32],
            flags: 0,
        }
    }
}
#[repr(C)]
pub struct HostGraphics {
    run: unsafe extern "C" fn(*const Request, *mut Reply) -> c_int,
    error: unsafe extern "C" fn() -> *const c_char,
}
pub const HOST_GRAPHICS: HostGraphics = HostGraphics {
    run: entry,
    error: last_error,
};

static STATE: LazyLock<Mutex<Graphics>> = LazyLock::new(|| Mutex::new(Graphics::default()));

/// `Graphics.frame_rate`: what a bitmap animation and a new frame play at
/// (the engine reads it for every `Bitmap` load and `add_frame`).
pub fn frame_rate() -> i32 {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .frame_rate
}

/// The average frame rate the frame counter shows (`Graphics::averageFrameRate`,
/// which the engine's loop reads once per frame while the counter is on).
pub fn average_fps() -> f64 {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .average_fps()
}

/// `Graphics.threadsafe`: whether the render lock is taken at all (the
/// engine's `lock`/`unlock` pair read it). True by default, as the C++ was.
pub fn threadsafe() -> bool {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .threadsafe
}

/// The screen the game draws in — `Graphics#width`/`#height`, the low
/// resolution screen the engine lays its scenes out in.
///
/// A viewport's effects cover exactly it (`Viewport`'s quads span the screen),
/// and the host builds those quads itself, so it asks for the size here instead
/// of being handed it in a frame.
pub fn screen_size() -> [i32; 2] {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .sc_res_lores
}

/// A host-driven fast-forward: draw one step in [present_every] and run the rest without a picture (0 or 1 draws every
/// step). The game's own loop, its input and its clock run every step, so nothing inside the game is skipped — the host
/// paces the steps and the picture is thinned out, which is what makes a ternary speed possible without the game's own
/// speed-up (whose skipped `Graphics.update` corrupts the guest's heap).
pub fn set_fast_forward(present_every: i32) {
    let mut graphics = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    graphics.set_fast_forward(present_every);
}

/// Hands pacing to the host, or returns to the engine's configured pacing.
/// The host must not compete with the engine's sleeps or late-frame skipping.
pub fn set_external_pacing(enabled: bool) {
    let mut graphics = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    graphics.set_external_pacing(enabled);
}
thread_local! {
    static ERROR: std::cell::RefCell<CString> =
        std::cell::RefCell::new(CString::new("Graphics operation failed").unwrap());
}

unsafe extern "C" fn last_error() -> *const c_char {
    ERROR.with(|e| e.borrow().as_ptr())
}

unsafe extern "C" fn entry(request: *const Request, reply: *mut Reply) -> c_int {
    if request.is_null() || reply.is_null() {
        return 0;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the facade passes live packets for the duration of the call.
        let r = unsafe { &*request };
        let out = run(r.op, r.a, r.b, r.c, r.d, r.e, r.values)?;
        // SAFETY: writable for one Reply (checked above).
        unsafe { *reply = out };
        Ok::<(), String>(())
    }));
    match outcome {
        Ok(Ok(())) => 1,
        other => {
            let message = match other {
                Ok(Err(error)) => error,
                _ => "Graphics host panicked".to_string(),
            };
            ERROR.with(|e| *e.borrow_mut() = CString::new(message.replace('\0', " ")).unwrap());
            0
        }
    }
}

/// The frame sequencer's (`frame_host.rs`) one operation of the engine's
/// `Graphics` state: what the C facade's `gra` packet ran, with the failure
/// the facade raised as `MKXPError` instead of thrown. The operation runs on
/// the render thread, as every `Graphics` call does.
pub(crate) fn run(
    op: i32,
    a: i32,
    b: i32,
    c: i32,
    d: i32,
    e: i32,
    values: [f64; 8],
) -> Result<Reply, String> {
    let request = Request {
        op,
        a,
        b,
        c,
        d,
        e,
        values,
    };
    let mut out = Reply::default();
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .execute(&request, &mut out)?;
    Ok(out)
}

/// The frame clock (`FPSLimiter`), in nanoseconds.
struct Limiter {
    last: Instant,
    /// Ticks (nanoseconds) per frame.
    tpf: i64,
    disabled: bool,
    adj_last: Instant,
    /// How far behind or ahead of the ideal timestep we are.
    ideal_diff: i64,
    reset: bool,
}

impl Limiter {
    fn new(fps: i32) -> Self {
        let now = Instant::now();
        let mut limiter = Self {
            last: now,
            tpf: 0,
            disabled: false,
            adj_last: now,
            ideal_diff: 0,
            reset: false,
        };
        limiter.set_desired_fps(fps);
        limiter
    }

    fn set_desired_fps(&mut self, fps: i32) {
        self.tpf = 1_000_000_000 / i64::from(fps.max(1));
    }

    fn delay(&mut self) {
        if self.disabled {
            return;
        }
        let tick_delta = self.last.elapsed().as_nanos() as i64;
        let mut to_delay = self.tpf - tick_delta - self.ideal_diff;
        if to_delay < 0 {
            to_delay = 0;
        }
        if to_delay > 0 {
            std::thread::sleep(Duration::from_nanos(to_delay as u64));
        }
        let now = Instant::now();
        self.last = now;
        let diff = (now - self.adj_last).as_nanos() as i64;
        self.adj_last = now;
        self.ideal_diff += diff - self.tpf;
        if self.reset {
            self.ideal_diff = 0;
            self.reset = false;
        }
    }

    fn reset_adjust(&mut self) {
        self.reset = true;
    }

    fn frame_skip_required(&self) -> bool {
        // A clock that was just re-armed (the first frame after a pause or a
        // halt) is not late by definition: the pause is not a frame the game
        // dropped, and skipping it would cost a step of the game for nothing.
        !self.disabled && !self.reset && self.ideal_diff > self.tpf
    }
}

/// The screen and window geometry (`GraphicsPrivate`).
struct Graphics {
    sc_res: [i32; 2],
    sc_res_lores: [i32; 2],
    sc_size: [i32; 2],
    win_size: [i32; 2],
    sc_offset: [i32; 2],
    backing_scale: f64,
    integer_scale: [i32; 2],
    integer_active: bool,
    integer_last_mile: bool,
    fixed_aspect: bool,
    smooth_scaling: i32,
    frame_rate: i32,
    frame_count: i32,
    brightness: i32,
    use_frame_skip: bool,
    frozen: bool,
    threadsafe: bool,
    host_frozen: i32,
    host_current: i32,
    last_update: f64,
    avg: VecDeque<f64>,
    last_avg: f64,
    limiter: Limiter,
    // Host policy, independent of the limiter rebuilt by CREATE and edited by APPLY_SPEED.
    external_pacing: bool,
    /// A host-driven fast-forward: present one step in this many, running the rest without drawing (0 = off).
    present_every: i32,
    applied_speed: f32,
    /// Presentations fast-forward has skipped in a row (`SKIP_FLOOR`).
    skipped: u32,
    sync_to_refresh: bool,
    refresh_rate: i32,
    fixed_framerate: i32,
    vsync: bool,
    def_screen: [i32; 2],
    def_frame_rate: i32,
    fade: Option<(i32, f32, f32, i32)>,
    repeat_fps: i32,
    display_size: [i32; 2],
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            sc_res: DEF_SCREEN,
            sc_res_lores: DEF_SCREEN,
            sc_size: DEF_SCREEN,
            win_size: DEF_SCREEN,
            sc_offset: [0, 0],
            backing_scale: 1.0,
            integer_scale: [0, 0],
            integer_active: false,
            integer_last_mile: false,
            fixed_aspect: false,
            smooth_scaling: 0,
            frame_rate: DEF_FRAMERATE,
            frame_count: 0,
            brightness: 255,
            use_frame_skip: false,
            frozen: false,
            threadsafe: true,
            host_frozen: 0,
            host_current: 0,
            last_update: 0.0,
            avg: VecDeque::new(),
            last_avg: 0.0,
            limiter: Limiter::new(DEF_FRAMERATE),
            external_pacing: false,
            present_every: 0,
            applied_speed: 1.0,
            skipped: 0,
            sync_to_refresh: false,
            refresh_rate: 0,
            fixed_framerate: 0,
            vsync: false,
            def_screen: DEF_SCREEN,
            def_frame_rate: DEF_FRAMERATE,
            fade: None,
            repeat_fps: 0,
            display_size: [0, 0],
        }
    }
}

impl Graphics {
    /// `findHighestFittingScale`.
    fn highest_scale(base: i32, target: i32) -> i32 {
        let mut scale = 1i32;
        while (base as i64) * (scale as i64) <= target as i64 {
            scale += 1;
        }
        (scale - 1).max(1)
    }

    /// `findHighestIntegerScale`; true when the factor changed.
    fn find_highest_integer_scale(&mut self) -> bool {
        let mut scale = [
            Self::highest_scale(self.sc_res[0], self.win_size[0]),
            Self::highest_scale(self.sc_res[1], self.win_size[1]),
        ];
        if self.fixed_aspect {
            let smaller = scale[0].min(scale[1]);
            scale = [smaller, smaller];
        }
        if scale == self.integer_scale {
            return false;
        }
        self.integer_scale = scale;
        true
    }

    /// `recalculateScreenSize`: the picture's size and offset in the window.
    /// Returns `Some(x, y, w, h)` when the host's layout hook must place it.
    fn recalculate_screen_size(&mut self) -> Option<[i32; 4]> {
        self.sc_size = self.win_size;

        if !self.fixed_aspect
            && (!self.integer_active || (self.integer_active && self.integer_last_mile))
        {
            self.sc_offset = [0, 0];
            return None;
        }

        if self.integer_active && !self.integer_last_mile {
            self.sc_offset = [
                (self.win_size[0] / 2) - (self.sc_res[0] / 2) * self.integer_scale[0],
                (self.win_size[1] / 2) - (self.sc_res[1] / 2) * self.integer_scale[1],
            ];
            self.sc_size = [
                self.sc_res[0] * self.integer_scale[0],
                self.sc_res[1] * self.integer_scale[1],
            ];
            return None;
        }

        let res_ratio = self.sc_res[0] as f32 / self.sc_res[1] as f32;
        let win_ratio = self.win_size[0] as f32 / self.win_size[1] as f32;
        if res_ratio > win_ratio {
            self.sc_size[1] = (self.sc_size[0] as f32 / res_ratio) as i32;
        } else if res_ratio < win_ratio {
            self.sc_size[0] = (self.sc_size[1] as f32 * res_ratio) as i32;
        }
        self.sc_offset = [
            ((self.win_size[0] - self.sc_size[0]) as f32 / 2.0) as i32,
            ((self.win_size[1] - self.sc_size[1]) as f32 / 2.0) as i32,
        ];

        /* GL counts from the bottom; Susanoo works with a top-left origin. */
        let x = self.sc_offset[0];
        let y = self.win_size[1] - self.sc_offset[1] - self.sc_size[1];
        Some([x, y, self.sc_size[0], self.sc_size[1]])
    }

    /// The layout hook's answer: the picture as finally placed.
    fn set_layout(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.sc_size = [w, h];
        self.sc_offset = [x, self.win_size[1] - y - h];
    }

    fn ratio(&self) -> [f64; 2] {
        [
            self.sc_res[0] as f64 / self.sc_size[0] as f64 * self.backing_scale,
            self.sc_res[1] as f64 / self.sc_size[1] as f64 * self.backing_scale,
        ]
    }

    fn screen_offset(&self) -> [i32; 2] {
        [
            (self.sc_offset[0] as f64 / self.backing_scale) as i32,
            (self.sc_offset[1] as f64 / self.backing_scale) as i32,
        ]
    }

    fn set_brightness(&mut self, value: i32) {
        let value = value.clamp(0, 255);
        self.brightness = value;
    }

    /// The brightness in 0..1, what the compositor dims by.
    fn brightness_norm(&self) -> f64 {
        self.brightness as f64 / 255.0
    }

    fn set_frame_rate(&mut self, value: i32) {
        self.frame_rate = value.max(1);
        if self.sync_to_refresh || self.fixed_framerate > 0 {
            return;
        }
        self.limiter.set_desired_fps(self.frame_rate);
    }

    fn scale(&self) -> f64 {
        (self.win_size[1] as f64 / self.backing_scale) / self.sc_res[1] as f64
    }

    fn set_fast_forward(&mut self, present_every: i32) {
        self.present_every = present_every.max(0);
        self.skipped = 0;
        self.limiter.reset_adjust();
    }

    fn set_external_pacing(&mut self, enabled: bool) {
        self.external_pacing = enabled;
        self.limiter.reset_adjust();
    }

    fn execute(&mut self, r: &Request, out: &mut Reply) -> Result<(), String> {
        match r.op {
            op::CREATE => {
                let def = [r.values[0] as i32, r.values[1] as i32];
                self.def_screen = def;
                self.def_frame_rate = r.a;
                self.sc_res_lores = def;
                self.sc_res = if r.values[2] != 0.0 {
                    [
                        (r.values[3] * def[0] as f64).round() as i32,
                        (r.values[3] * def[1] as f64).round() as i32,
                    ]
                } else {
                    def
                };
                self.sc_size = self.sc_res;
                self.win_size = def;
                self.fixed_aspect = r.values[4] != 0.0;
                self.use_frame_skip = r.values[5] != 0.0;
                self.integer_active = r.values[6] != 0.0;
                self.integer_last_mile = r.values[7] != 0.0;
                self.sync_to_refresh = r.b != 0;
                self.refresh_rate = r.c;
                self.fixed_framerate = r.d;
                self.vsync = r.e != 0;
                self.frame_rate = self.def_frame_rate;
                self.limiter = Limiter::new(self.def_frame_rate);
                if self.sync_to_refresh {
                    self.frame_rate = self.refresh_rate;
                    self.limiter.disabled = true;
                } else if self.fixed_framerate > 0 {
                    self.limiter.set_desired_fps(self.fixed_framerate);
                } else if self.fixed_framerate < 0 {
                    self.limiter.disabled = true;
                }
                self.limiter.reset_adjust();
                if let Some([x, y, w, h]) = self.recalculate_screen_size() {
                    out.flags |= 1;
                    out.values[..4].copy_from_slice(&[x as f64, y as f64, w as f64, h as f64]);
                }
            }
            op::STATE => {
                let ratio = self.ratio();
                let offset = self.screen_offset();
                let avg = self.average_fps();
                let values = [
                    self.sc_res_lores[0] as f64,
                    self.sc_res_lores[1] as f64,
                    self.sc_res[0] as f64,
                    self.sc_res[1] as f64,
                    self.sc_size[0] as f64,
                    self.sc_size[1] as f64,
                    self.win_size[0] as f64,
                    self.win_size[1] as f64,
                    self.sc_offset[0] as f64,
                    self.sc_offset[1] as f64,
                    ratio[0],
                    ratio[1],
                    offset[0] as f64,
                    offset[1] as f64,
                    self.frame_rate as f64,
                    self.frame_count as f64,
                    self.brightness as f64,
                    self.frozen as i32 as f64,
                    self.use_frame_skip as i32 as f64,
                    self.integer_active as i32 as f64,
                    self.integer_last_mile as i32 as f64,
                    self.threadsafe as i32 as f64,
                    self.fixed_aspect as i32 as f64,
                    self.smooth_scaling as f64,
                    self.scale(),
                    self.sc_size[0] as f64,
                    self.sc_size[1] as f64,
                    self.host_frozen as f64,
                    self.host_current as f64,
                    avg,
                    self.last_update,
                    self.backing_scale,
                ];
                out.values[..values.len()].copy_from_slice(&values);
            }
            op::SET_FRAME_RATE => self.set_frame_rate(r.a),
            op::SET_BRIGHTNESS => {
                self.set_brightness(r.a);
                out.values[0] = self.brightness_norm();
            }
            op::SET_FRAMESKIP => self.use_frame_skip = r.a != 0,
            op::SET_FIXED_ASPECT => {
                self.fixed_aspect = r.a != 0;
                self.recalculate_screen_size();
                self.find_highest_integer_scale();
                self.recalculate_screen_size();
            }
            op::SET_SMOOTH_SCALING => self.smooth_scaling = r.a,
            op::SET_INTEGER_SCALING => {
                self.integer_active = r.a != 0;
                self.find_highest_integer_scale();
                self.find_highest_integer_scale();
                self.recalculate_screen_size();
            }
            op::SET_LAST_MILE => {
                self.integer_last_mile = r.a != 0;
                self.recalculate_screen_size();
            }
            op::SET_THREADSAFE => self.threadsafe = r.a != 0,
            op::SET_SCALE => {
                let factor = r.values[0].clamp(0.5, 4.0);
                if factor == self.scale() {
                    out.values[0] = 0.0;
                } else {
                    out.values[0] = 1.0;
                    out.values[1] = self.sc_res[0] as f64 * factor;
                    out.values[2] = self.sc_res[1] as f64 * factor;
                }
            }
            op::RESET => {
                self.limiter.reset_adjust();
                self.frozen = false;
                self.set_frame_rate(self.def_frame_rate);
                self.set_brightness(255);
            }
            op::FRAME_RESET => self.limiter.reset_adjust(),
            op::AVERAGE_FPS => out.values[0] = self.average_fps(),
            op::AVG_SAMPLE => {
                if self.avg.len() > AVG_SAMPLES - 1 {
                    self.avg.pop_front();
                }
                self.avg.push_back(r.values[0] - self.last_avg);
                self.last_avg = r.values[0];
            }
            op::APPLY_SPEED => {
                let speed = r.values[0] as f32;
                if speed == self.applied_speed {
                    out.values[0] = -1.0;
                } else {
                    self.applied_speed = speed;
                    // The new rate starts with a clean slate: the frames the
                    // old one skipped do not count against the floor.
                    self.skipped = 0;
                    crate::host::log(&format!(
                        "graphics: speed {speed} frame rate {}",
                        self.frame_rate
                    ));
                    if speed > 1.0 {
                        out.values[0] = 0.0;
                        self.limiter.disabled = false;
                        self.limiter
                            .set_desired_fps(((self.frame_rate as f32 * speed) as i32).max(1));
                    } else {
                        out.values[0] = if self.vsync { 1.0 } else { 0.0 };
                        if self.sync_to_refresh {
                            self.limiter.disabled = true;
                        } else {
                            self.limiter.set_desired_fps(self.frame_rate);
                        }
                    }
                }
            }
            op::DELAY => {
                if !self.external_pacing {
                    self.limiter.delay();
                }
            }
            op::FRAME_DONE => self.frame_count += 1,
            op::FRAME_SKIP_REQUIRED => {
                out.values[0] =
                    (!self.external_pacing && self.limiter.frame_skip_required()) as i32 as f64;
            }
            op::RESET_ADJUST => self.limiter.reset_adjust(),
            op::WINDOW_RESIZED => {
                let (win_w, draw_w, draw_h) = (r.a, r.c, r.d);
                self.backing_scale = if win_w != 0 {
                    (draw_w / win_w) as f64
                } else {
                    1.0
                };
                self.win_size = [draw_w, draw_h];
                if self.integer_active {
                    self.find_highest_integer_scale();
                }
                if let Some([x, y, w, h]) = self.recalculate_screen_size() {
                    out.flags |= 1;
                    out.values[..4].copy_from_slice(&[x as f64, y as f64, w as f64, h as f64]);
                }
            }
            op::SET_LAYOUT => self.set_layout(r.a, r.b, r.c, r.d),
            op::RESIZE_SCREEN => {
                let lores = [r.a, r.b];
                let mut size = lores;
                if r.values[1] != 0.0 {
                    size = [
                        (r.values[0] * lores[0] as f64).round() as i32,
                        (r.values[0] * lores[1] as f64).round() as i32,
                    ];
                }
                if self.sc_res == size && self.sc_res_lores == lores {
                    out.values[2] = 0.0;
                    out.values[0] = size[0] as f64;
                    out.values[1] = size[1] as f64;
                } else {
                    self.sc_res = size;
                    self.sc_res_lores = lores;
                    if self.integer_active {
                        self.find_highest_integer_scale();
                    }
                    out.values[0] = size[0] as f64;
                    out.values[1] = size[1] as f64;
                    out.values[2] = 1.0;
                }
            }
            op::FREEZE => {
                self.frozen = true;
                if self.host_frozen == 0 {
                    self.host_frozen = crate::render::bitmap_api::keep_slot();
                }
                out.values[0] = self.host_frozen as f64;
            }
            op::TRANSITION_BEGIN => {
                if !self.frozen {
                    out.values[0] = 0.0;
                    return Ok(());
                }
                /* `clamp(vague, 1, 256)`, then normalised. */
                let vague = r.b.clamp(1, 256);
                out.values[0] = 1.0;
                out.values[1] = (vague as f64) / 256.0;
                self.set_brightness(255);
                if self.host_current == 0 {
                    self.host_current = crate::render::bitmap_api::keep_slot();
                }
                out.values[2] = self.host_current as f64;
            }
            op::TRANSITION_STEP => {
                out.values[0] = ((r.a as f32) * (1.0f32 / r.b as f32)) as f64;
            }
            op::TRANSITION_END => self.frozen = false,
            op::FADE_BEGIN => {
                /* The engine captures the brightness once, before the loop. */
                let curr = self.brightness as f32;
                self.fade = Some((r.a, curr, 255.0 - curr, r.b.max(1)));
            }
            op::FADE_STEP => {
                let (direction, curr, diff, duration) = self.fade.unwrap_or_else(|| {
                    let curr = self.brightness as f32;
                    (r.a, curr, 255.0 - curr, r.b.max(1))
                });
                let duration = duration as f32;
                let value = if direction == 0 {
                    /* fadeout: duration-1 down to 0 */
                    diff + (curr / duration) * r.c as f32
                } else {
                    curr + (diff / duration) * r.c as f32
                };
                self.set_brightness(value as i32);
                out.values[0] = self.brightness as f64;
                out.values[1] = self.brightness_norm();
                /* What a flat quad must draw over the picture to dim it. */
                out.values[2] = 1.0 - self.brightness_norm();
                /* Whether the frozen picture (not the live one) is dimmed. */
                out.values[3] = self.frozen as i32 as f64;
            }
            op::REPEAT_FPS => {
                /* Graphics::update's rounding of the average frame rate. */
                let mult = 2.0;
                let mut afr = self.average_fps().abs();
                afr += mult / 2.0;
                afr -= afr % mult;
                out.values[0] = afr.floor();
                self.repeat_fps = out.values[0] as i32;
            }
            op::DISPLAY_SIZE => {
                let backing = self.backing_scale;
                out.values[0] = (r.a as f64 / backing).floor();
                out.values[1] = (r.b as f64 / backing).floor();
                self.display_size = [out.values[0] as i32, out.values[1] as i32];
            }
            op::UPDATE_STEP => out.values[0] = self.update_step() as f64,
            op::SCREEN_DIM => {
                let (dim, alpha) = self.screen_dim();
                out.values[0] = dim as i32 as f64;
                out.values[1] = alpha as f64;
            }
            op::SET_LAST_UPDATE => self.last_update = r.values[0],
            op::GET_DELTA => out.values[0] = r.values[0] - self.last_update,
            op::RESIZE_WINDOW_CHECK => {
                let same = r.a as f64 == self.win_size[0] as f64 / self.backing_scale
                    && r.b as f64 == self.win_size[1] as f64 / self.backing_scale;
                out.values[0] = (!same) as i32 as f64;
            }
            op::SCALE => out.values[0] = self.scale(),
            op::SET_FRAME_COUNT => self.frame_count = r.a,
            other => return Err(format!("Unknown Graphics command {other}")),
        }
        Ok(())
    }

    /// `Graphics.update`'s decision, taken after the sync point: nothing is
    /// stepped while frozen; a late frame is skipped when frame skip is on
    /// (its delay and count happen here); otherwise the clock is re-synced
    /// and the frame is drawn.
    ///
    /// Fast-forward reaches the same branch for a different reason. Its frame
    /// budget (`frame_rate * multiplier`) is above what the display can be
    /// given, and every presented frame costs the display's own time on top of
    /// that budget, so spending the multiplier on presentations alone caps the
    /// game at the display's rate: the step is what the player asked to run
    /// faster, the picture is not. Such a frame is therefore *stepped* and not
    /// presented — the game's own loop still runs, `Input.update` is still
    /// taken, `Graphics.frame_count` still moves, and the next frame that is
    /// presented is one of those steps. `SKIP_FLOOR` bounds it so a device that
    /// cannot keep up with the multiplier still shows the game.
    fn update_step(&mut self) -> i32 {
        if self.frozen {
            return frame_step::FROZEN;
        }
        // A host that asked for a fast-forward gets one drawn step in `present_every`: the game's own loop, its input and
        // its clock run every time, only the picture is thinned out (the host paces the steps itself).
        if self.present_every > 1 {
            if self.skipped + 1 < self.present_every as u32 {
                self.frame_count += 1;
                self.skipped += 1;
                return frame_step::SKIPPED;
            }
            self.skipped = 0;
            return frame_step::DRAW;
        }
        if self.limiter.frame_skip_required() {
            let fast_forwarding = self.applied_speed > 1.0 && self.skipped < SKIP_FLOOR;
            if self.use_frame_skip || fast_forwarding {
                self.limiter.delay();
                self.frame_count += 1;
                self.skipped += 1;
                return frame_step::SKIPPED;
            }
            self.limiter.reset_adjust();
        }
        self.skipped = 0;
        frame_step::DRAW
    }

    /// Whether the screen dims and the alpha of its flat quad: none at full
    /// brightness, else `1.0f - brightNorm` in the engine's float arithmetic.
    fn screen_dim(&self) -> (bool, f32) {
        let norm = self.brightness_norm() as f32;
        (norm < 1.0, 1.0f32 - norm)
    }

    fn average_fps(&self) -> f64 {
        if self.avg.is_empty() {
            return 0.0;
        }
        let sum: f64 = self.avg.iter().sum();
        1.0 / (sum / self.avg.len() as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(op: i32) -> Request {
        Request {
            op,
            a: 0,
            b: 0,
            c: 0,
            d: 0,
            e: 0,
            values: [0.0; 8],
        }
    }

    fn created(fixed_aspect: bool) -> Graphics {
        let mut g = Graphics::default();
        let mut r = request(op::CREATE);
        r.a = DEF_FRAMERATE;
        r.values = [
            640.0,
            480.0,
            0.0,
            1.0,
            fixed_aspect as i32 as f64,
            0.0,
            0.0,
            0.0,
        ];
        g.execute(&r, &mut Reply::default()).unwrap();
        g
    }

    #[test]
    fn a_host_fast_forward_draws_one_step_in_n() {
        let mut g = Graphics::default();
        g.set_external_pacing(true);
        g.present_every = 3;
        let mut steps = Vec::new();
        for _ in 0..9 {
            steps.push(g.update_step());
        }
        let drawn = steps.iter().filter(|s| **s == frame_step::DRAW).count();
        assert_eq!(drawn, 3, "one drawn step in three: {steps:?}");
        g.present_every = 0;
        steps.clear();
        for _ in 0..3 {
            steps.push(g.update_step());
        }
        assert_eq!(steps.iter().filter(|s| **s == frame_step::DRAW).count(), 3);
    }

    #[test]
    fn external_pacing_survives_graphics_creation_and_speed_changes() {
        let mut g = Graphics::default();
        g.set_external_pacing(true); // The WASI reactor sets this before engine boot.
        let mut create = request(op::CREATE);
        create.a = 40;
        create.values[0] = 640.0;
        create.values[1] = 480.0;
        let mut out = Reply::default();
        g.execute(&create, &mut out).unwrap();
        let mut speed = request(op::APPLY_SPEED);
        speed.values[0] = 2.0;
        g.execute(&speed, &mut out).unwrap();
        assert!(!g.limiter.disabled); // Internal settings may still enable their limiter.
        g.limiter.reset = false;
        g.limiter.ideal_diff = 2 * g.limiter.tpf;
        let last = g.limiter.last;
        g.execute(&request(op::DELAY), &mut out).unwrap();
        assert_eq!(g.limiter.last, last);
        g.execute(&request(op::FRAME_SKIP_REQUIRED), &mut out)
            .unwrap();
        assert_eq!(out.values[0], 0.0);
        g.set_external_pacing(false);
        g.limiter.reset = false;
        g.execute(&request(op::FRAME_SKIP_REQUIRED), &mut out)
            .unwrap();
        assert_eq!(out.values[0], 1.0);
    }

    /// The screen a viewport's effects cover is the low-resolution one the
    /// engine lays its scenes out in (`Graphics#width`/`#height`), which is
    /// `MKXPZ_GRAPHICS_STATE`'s first pair.
    #[test]
    fn the_screen_size_is_the_low_resolution_one() {
        let default = Graphics::default().sc_res_lores;
        assert_eq!(screen_size(), default);
        assert_eq!(default, DEF_SCREEN);
    }

    #[test]
    fn a_fixed_aspect_window_places_the_picture_and_asks_the_layout_hook() {
        let mut g = created(true);
        let mut r = request(op::WINDOW_RESIZED);
        (r.a, r.b, r.c, r.d) = (1920, 1080, 1920, 1080);
        let mut out = Reply::default();
        g.execute(&r, &mut out).unwrap();
        assert_eq!(out.flags & 1, 1);
        // 640x480 into 1920x1080: height binds, 1440x1080 centred.
        assert_eq!(&out.values[..4], &[240.0, 0.0, 1440.0, 1080.0]);
        let mut r = request(op::SET_LAYOUT);
        (r.a, r.b, r.c, r.d) = (240, 100, 1440, 900);
        g.execute(&r, &mut Reply::default()).unwrap();
        assert_eq!(g.sc_size, [1440, 900]);
        assert_eq!(g.sc_offset, [240, 1080 - 100 - 900]);
    }

    #[test]
    fn without_fixed_aspect_the_picture_fills_the_window() {
        let mut g = created(false);
        let mut r = request(op::WINDOW_RESIZED);
        (r.a, r.b, r.c, r.d) = (1000, 500, 1000, 500);
        let mut out = Reply::default();
        g.execute(&r, &mut out).unwrap();
        assert_eq!(out.flags & 1, 0);
        assert_eq!(g.sc_size, [1000, 500]);
        assert_eq!(g.sc_offset, [0, 0]);
    }

    #[test]
    fn integer_scaling_uses_the_smallest_whole_factor_and_centres() {
        let mut g = created(true);
        g.integer_active = true;
        g.find_highest_integer_scale();
        let mut r = request(op::WINDOW_RESIZED);
        (r.a, r.b, r.c, r.d) = (1920, 1080, 1920, 1080);
        g.execute(&r, &mut Reply::default()).unwrap();
        // min(3, 2) = 2 with fixed aspect.
        assert_eq!(g.integer_scale, [2, 2]);
        assert_eq!(g.sc_size, [1280, 960]);
        assert_eq!(
            g.sc_offset,
            [(1920 / 2) - (640 / 2) * 2, (1080 / 2) - (480 / 2) * 2]
        );
    }

    #[test]
    fn resize_screen_scales_for_hires_and_reports_a_change_once() {
        let mut g = created(false);
        let mut r = request(op::RESIZE_SCREEN);
        (r.a, r.b) = (800, 600);
        r.values = [2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let mut out = Reply::default();
        g.execute(&r, &mut out).unwrap();
        assert_eq!(&out.values[..3], &[1600.0, 1200.0, 1.0]);
        assert_eq!(g.sc_res_lores, [800, 600]);
        g.execute(&r, &mut out).unwrap();
        assert_eq!(out.values[2], 0.0);
    }

    #[test]
    fn fade_steps_walk_from_the_current_brightness_to_the_target() {
        let mut g = created(false);
        g.set_brightness(255);
        let mut r = request(op::FADE_BEGIN);
        (r.a, r.b) = (0, 4);
        g.execute(&r, &mut Reply::default()).unwrap();
        r = request(op::FADE_STEP);
        (r.a, r.b, r.c) = (0, 4, 3);
        let mut out = Reply::default();
        g.execute(&r, &mut out).unwrap();
        // fadeout, i=3: 0 + (255/4)*3 = 191.25 -> 191
        assert_eq!(out.values[0], 191.0);
        r = request(op::FADE_BEGIN);
        (r.a, r.b) = (1, 4);
        g.execute(&r, &mut Reply::default()).unwrap();
        r = request(op::FADE_STEP);
        (r.a, r.b, r.c) = (1, 4, 1);
        g.execute(&r, &mut out).unwrap();
        // fadein from 191: 191 + ((255-191)/4)*1 = 207
        assert_eq!(out.values[0], 207.0);
        g.set_brightness(-5);
        assert_eq!(g.brightness, 0);
        g.set_brightness(999);
        assert_eq!(g.brightness, 255);
    }

    #[test]
    fn the_update_step_is_frozen_skipped_or_drawn() {
        let mut g = created(false);
        // CREATE leaves a pending clock re-sync; clear it to see what a frozen frame does.
        g.limiter.reset = false;
        g.frozen = true;
        assert_eq!(g.update_step(), frame_step::FROZEN);
        assert!(!g.limiter.reset);
        g.frozen = false;
        assert_eq!(g.update_step(), frame_step::DRAW);
        // A late frame with frame skip on is counted and not drawn.
        g.use_frame_skip = true;
        g.limiter.ideal_diff = g.limiter.tpf + 1;
        assert_eq!(g.update_step(), frame_step::SKIPPED);
        assert_eq!(g.frame_count, 1);
    }

    #[test]
    fn a_late_frame_without_frame_skip_resyncs_the_clock_and_is_drawn() {
        let mut g = created(false);
        g.limiter.ideal_diff = g.limiter.tpf + 1;
        assert_eq!(g.update_step(), frame_step::DRAW);
        assert_eq!(g.frame_count, 0);
        assert!(g.limiter.reset);
    }

    #[test]
    fn the_first_frame_after_a_pause_is_neither_late_nor_skipped() {
        // The game was parked at the menu (or asleep through a halt) for ten
        // seconds: the limiter's clock still counts from the last frame of the
        // game, exactly as a run of late frames would.
        let mut g = created(false);
        let stale = Instant::now() - Duration::from_secs(10);
        g.limiter.last = stale;
        g.limiter.adj_last = stale;
        g.limiter.ideal_diff = 10 * g.limiter.tpf;
        g.use_frame_skip = true;

        // `Graphics::frameReset`, which the pause loop runs on the way out.
        let mut r = request(op::FRAME_RESET);
        g.execute(&r, &mut Reply::default()).unwrap();

        // With frame skip on as well: a pause is not a late frame.
        assert_eq!(g.update_step(), frame_step::DRAW);
        assert_eq!(g.frame_count, 0, "the pause counted no frame");

        // The delay applies the re-arm, so the next frame starts from zero...
        r = request(op::DELAY);
        g.execute(&r, &mut Reply::default()).unwrap();
        assert_eq!(g.limiter.ideal_diff, 0);
        assert!(!g.limiter.reset);

        // ...and a genuinely late frame is skipped again.
        g.limiter.ideal_diff = g.limiter.tpf + 1;
        assert_eq!(g.update_step(), frame_step::SKIPPED);
        assert_eq!(g.frame_count, 1);
    }

    #[test]
    fn the_screen_dims_only_below_full_brightness() {
        let mut g = created(false);
        assert_eq!(g.screen_dim(), (false, 0.0));
        g.set_brightness(128);
        let (dim, alpha) = g.screen_dim();
        assert!(dim);
        assert_eq!(alpha, 1.0f32 - (128.0f64 / 255.0) as f32);
        g.set_brightness(0);
        assert_eq!(g.screen_dim(), (true, 1.0));
    }

    #[test]
    fn a_fade_step_reports_whether_the_frozen_picture_is_dimmed() {
        let mut g = created(false);
        let mut r = request(op::FADE_BEGIN);
        (r.a, r.b) = (0, 4);
        g.execute(&r, &mut Reply::default()).unwrap();
        r = request(op::FADE_STEP);
        (r.a, r.b, r.c) = (0, 4, 1);
        let mut out = Reply::default();
        g.execute(&r, &mut out).unwrap();
        assert_eq!(out.values[3], 0.0);
        g.frozen = true;
        g.execute(&r, &mut out).unwrap();
        assert_eq!(out.values[3], 1.0);
    }

    #[test]
    fn transition_progress_matches_the_engine_float_math() {
        let mut g = created(false);
        let mut r = request(op::TRANSITION_STEP);
        (r.a, r.b) = (10, 40);
        let mut out = Reply::default();
        g.execute(&r, &mut out).unwrap();
        assert_eq!(out.values[0], (10.0f32 * (1.0f32 / 40.0)) as f64);
    }

    /// `Graphics.delta`: the time since the last frame, in the seconds this
    /// port's clocks count. The binding converts it to the microseconds
    /// upstream answers (`graphics_engine::MICROSECONDS`); `tests/speed` is
    /// what catches a game's arithmetic if either half is wrong.
    #[test]
    fn the_frame_delta_is_the_time_since_the_last_update() {
        let mut g = created(false);
        let mut set = request(op::SET_LAST_UPDATE);
        set.values[0] = 10.0;
        g.execute(&set, &mut Reply::default()).unwrap();

        let mut get = request(op::GET_DELTA);
        get.values[0] = 10.025;
        let mut out = Reply::default();
        g.execute(&get, &mut out).unwrap();
        assert!((out.values[0] - 0.025).abs() < 1e-12, "{}", out.values[0]);
    }

    #[test]
    fn average_fps_keeps_a_rolling_window() {
        let mut g = created(false);
        for i in 0..100 {
            let mut r = request(op::AVG_SAMPLE);
            r.values[0] = i as f64 * 0.025;
            g.execute(&r, &mut Reply::default()).unwrap();
        }
        assert_eq!(g.avg.len(), AVG_SAMPLES);
        let fps = g.average_fps();
        assert!((fps - 40.0).abs() < 1.0, "{fps}");
    }

    #[test]
    fn frame_count_and_skip_state_survive_reset() {
        let mut g = created(false);
        let r = request(op::FRAME_DONE);
        g.execute(&r, &mut Reply::default()).unwrap();
        g.execute(&r, &mut Reply::default()).unwrap();
        assert_eq!(g.frame_count, 2);
        g.execute(&request(op::RESET), &mut Reply::default())
            .unwrap();
        assert_eq!(g.frame_count, 2);
        assert_eq!(g.brightness, 255);
        assert_eq!(g.frame_rate, DEF_FRAMERATE);
        assert!(!g.frozen);
    }

    #[test]
    fn unknown_commands_and_packets_fail_without_unwinding() {
        let mut g = created(false);
        assert!(g.execute(&request(99), &mut Reply::default()).is_err());
        let mut out = Reply::default();
        unsafe {
            assert_eq!(entry(std::ptr::null(), &mut out), 0);
            let r = request(op::STATE);
            assert_eq!(entry(&r, std::ptr::null_mut()), 0);
        }
    }

    /// A frame the frame clock is more than a whole timestep behind: what a
    /// presented frame costs more than the budget does. `CREATE` arms the
    /// first frame (`reset`), and the first `delay` of a run clears that, so a
    /// test that starts at a late frame clears it too.
    fn late(g: &mut Graphics) {
        g.limiter.ideal_diff = 10_000_000_000;
        g.limiter.reset = false;
    }

    fn speed(g: &mut Graphics, multiplier: f64) {
        let mut r = request(op::APPLY_SPEED);
        r.values[0] = multiplier;
        g.execute(&r, &mut Reply::default()).unwrap();
    }

    /// Normal speed never skips: the display's own pace is the game's, and a
    /// frame the game did not get is a step the player loses.
    #[test]
    fn normal_speed_draws_every_late_frame() {
        let mut g = created(false);
        late(&mut g);
        let count = g.frame_count;
        assert_eq!(g.update_step(), frame_step::DRAW);
        assert_eq!(
            g.frame_count, count,
            "a drawn frame is counted by the present"
        );
        assert!(g.limiter.reset, "the clock is re-synced instead");
    }

    /// Fast-forward steps the game and skips only the picture, so the frame
    /// count and the game's own loop keep moving at the multiplied budget.
    #[test]
    fn fast_forward_skips_the_picture_and_not_the_step() {
        let mut g = created(false);
        speed(&mut g, 3.0);
        late(&mut g);
        let count = g.frame_count;

        assert_eq!(g.update_step(), frame_step::SKIPPED);
        assert_eq!(g.frame_count, count + 1, "a skipped frame is still a frame");
        assert_eq!(g.skipped, 1);
    }

    /// A device that cannot keep up with the multiplier skips every frame it
    /// is late for; the floor is what keeps the picture on the screen.
    #[test]
    fn fast_forward_presents_one_frame_in_skips_plus_one() {
        let mut g = created(false);
        speed(&mut g, 5.0);
        late(&mut g);

        for skipped in 1..=SKIP_FLOOR {
            assert_eq!(g.update_step(), frame_step::SKIPPED, "skip {skipped}");
        }
        assert_eq!(g.update_step(), frame_step::DRAW, "the floor presents");
        assert_eq!(g.skipped, 0, "and the count starts again");
        assert!(
            g.limiter.reset,
            "a frame presented by the floor is not a dropped one: the clock re-syncs"
        );
    }

    /// The configuration's own frame skip is upstream's: it skips as long as
    /// the frame is late, with no floor (the player asked for the picture to
    /// give way to the pace).
    #[test]
    fn the_configurations_frame_skip_has_no_floor() {
        let mut g = created(false);
        g.use_frame_skip = true;
        late(&mut g);
        for _ in 0..(SKIP_FLOOR * 2) {
            assert_eq!(g.update_step(), frame_step::SKIPPED);
        }
    }

    /// Turning fast-forward off gives the picture back at once: whatever the
    /// old rate skipped does not count against the new one.
    #[test]
    fn the_skip_count_belongs_to_the_speed_that_made_it() {
        let mut g = created(false);
        speed(&mut g, 5.0);
        late(&mut g);
        assert_eq!(g.update_step(), frame_step::SKIPPED);
        assert_eq!(g.skipped, 1);

        speed(&mut g, 1.0);
        assert_eq!(g.skipped, 0);
        assert_eq!(g.update_step(), frame_step::DRAW);
    }
}
