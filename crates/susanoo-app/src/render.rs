//! The engine's frames drawn by `susanoo-render` (`MkxpzHostRender` in
//! the old host ABI).
//!
//! The engine describes each frame as textured quads (the engine's own
//! `display/` classes ask the scene objects here for what to draw) and this
//! side draws them on its own device — Vulkan first, OpenGL ES when Vulkan
//! cannot present here — and presents the picture on the platform's surface.
//! `tests/golden` is the reference.
//!
//! The picture's target is the native `ANativeWindow` behind a `SurfaceView`
//! in the host application (`main_surface.rs`); the device proved on it is the
//! one every later swapchain is made on, and a game's textures survive a
//! rotation.
//!
//! On Android, where an app gets no environment, settings come from system
//! properties (`debug.susanoo.render`): `present` (the default) shows this
//! side's picture; `off` leaves the window alone.
//!
//! Every entry point is caught: a panic never unwinds into the engine, and a
//! device that cannot be opened turns the renderer off for the run.

// The present target and the surface probe exist on Android only: a desktop
// run has no platform surface (it draws offscreen, in the tests).
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard};

use susanoo_render::{
    Backdrop, BitmapBlend, BitmapFilter, BlendMode, Draw, Filter, Gpu, Letterbox, Quad, QuadBatch,
    Renderer, Target, Texture, TextureId, Transition,
};

/// `MkxpzRenderQuad` from the old host ABI, shared with the scene objects.
pub use susanoo_scene::RenderQuad;

/// Frees a texture id one of the engine's own elements holds (a window's base
/// target; the engine's `HostRender::freeTexture`): the renderer forgets the
/// picture behind it. Ids at or below 0 are ignored, as they were there.
pub fn free_texture_id(id: i32) {
    if id > 0 {
        // SAFETY: the entry is this module's own function and the user pointer
        // is the one the table holds.
        unsafe { (HOST_RENDER.free_texture)(HOST_RENDER.user, id) }
    }
}

/// `MkxpzHostRender` from the old host ABI.
#[repr(C)]
pub struct HostRender {
    begin_frame: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    end_frame: unsafe extern "C" fn(*mut c_void),
    upload_texture: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, *const u8),
    free_texture: unsafe extern "C" fn(*mut c_void, c_int),
    draw_quad: unsafe extern "C" fn(*mut c_void, *const RenderQuad),
    snapshot: unsafe extern "C" fn(*mut c_void),
    begin_target: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int),
    end_target: unsafe extern "C" fn(*mut c_void),
    keep_frame: unsafe extern "C" fn(*mut c_void, c_int),
    transition: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, f32, f32),
    bitmap_fill: unsafe extern "C" fn(*mut c_void, c_int, *const c_int, *const f32),
    bitmap_copy: unsafe extern "C" fn(*mut c_void, c_int, *const f32, c_int, *const f32, c_int),
    bitmap_blend:
        unsafe extern "C" fn(*mut c_void, c_int, *const f32, c_int, *const f32, f32, c_int),
    bitmap_gradient:
        unsafe extern "C" fn(*mut c_void, c_int, *const c_int, *const f32, *const f32, c_int),
    bitmap_hue: unsafe extern "C" fn(*mut c_void, c_int, f32),
    bitmap_blur: unsafe extern "C" fn(*mut c_void, c_int),
    screen_on_host: unsafe extern "C" fn(*mut c_void) -> c_int,
    read_texture_fn: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, *mut u8) -> c_int,
    max_texture_size: unsafe extern "C" fn(*mut c_void) -> c_int,
    bitmap_radial_blur: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int),
    bitmap_create: unsafe extern "C" fn(*mut c_void, c_int, c_int, *const u8, c_int) -> c_int,
    bitmap_free: unsafe extern "C" fn(*mut c_void, c_int),
    bitmap_size: unsafe extern "C" fn(*mut c_void, c_int, *mut c_int, *mut c_int) -> c_int,
    bitmap_texture: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    bitmap_pixels:
        unsafe extern "C" fn(*mut c_void, c_int, *mut *mut u8, *mut c_int, *mut c_int) -> c_int,
    bitmap_read: unsafe extern "C" fn(*mut c_void, c_int, *mut u8) -> c_int,
    bitmap_write: unsafe extern "C" fn(*mut c_void, c_int, *const u8) -> c_int,
    push_clip: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_int),
    pop_clip: unsafe extern "C" fn(*mut c_void),
    user: *mut c_void,
}

// SAFETY: the table holds functions and a null user pointer only.
unsafe impl Sync for HostRender {}

pub const HOST_RENDER: HostRender = HostRender {
    begin_frame,
    end_frame,
    upload_texture,
    free_texture,
    draw_quad,
    snapshot,
    begin_target,
    end_target,
    keep_frame,
    transition,
    bitmap_fill,
    bitmap_copy,
    bitmap_blend,
    bitmap_gradient,
    bitmap_hue,
    bitmap_blur,
    screen_on_host,
    read_texture_fn: read_texture_into,
    max_texture_size,
    bitmap_radial_blur,
    bitmap_create,
    bitmap_free,
    bitmap_size,
    bitmap_texture,
    bitmap_pixels,
    bitmap_read,
    bitmap_write: bitmap_write_fn,
    push_clip,
    pop_clip,
    user: std::ptr::null_mut(),
};

/// `MkxpzHostWindow` from the old host ABI: how the engine shows a frame.
#[repr(C)]
pub struct HostWindow {
    swap: unsafe extern "C" fn(*mut c_void),
    set_swap_interval: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    drawable_size: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int),
    user: *mut c_void,
}

// SAFETY: the table holds functions and a null user pointer only.
unsafe impl Sync for HostWindow {}

pub const HOST_WINDOW: HostWindow = HostWindow {
    swap,
    set_swap_interval,
    drawable_size,
    user: std::ptr::null_mut(),
};

/// The engine finished a frame: show the host's picture of it.
unsafe extern "C" fn swap(_user: *mut c_void) {
    let _ = guarded(false, present);
}

/// Vertical sync is the present mode's business: `Fifo` waits for it.
unsafe extern "C" fn set_swap_interval(_user: *mut c_void, interval: c_int) -> c_int {
    let _ = interval;
    0
}

unsafe extern "C" fn drawable_size(_user: *mut c_void, width: *mut c_int, height: *mut c_int) {
    let (w, h) = drawable();
    if !width.is_null() {
        // SAFETY: the caller passes writable pointers (the old host ABI).
        unsafe { width.write(w as c_int) };
    }
    if !height.is_null() {
        // SAFETY: as above.
        unsafe { height.write(h as c_int) };
    }
}

/// The drawable size the engine's frame mapping reads: the platform's surface.
fn drawable() -> (u32, u32) {
    #[cfg(target_os = "android")]
    if let Some(target) = crate::main_surface::target() {
        return target.size;
    }
    let (width, height) = crate::window::drawable();
    (width.max(0) as u32, height.max(0) as u32)
}

/// `MKXPZ_RENDER_WHITE` and `MKXPZ_RENDER_SNAPSHOT`, and where they live
/// among the textures (the engine's own ids count up from 1).
const WHITE: i32 = 0;
const SNAPSHOT: i32 = -1;

fn texture_id(id: i32) -> TextureId {
    match id {
        // Below the top bit, which TextureId keeps for linear sampling.
        SNAPSHOT => TextureId(u32::MAX >> 1),
        id => TextureId(id.max(0) as u32),
    }
}

/// A scratch id for the copy a self-blit samples (the engine's ids count up
/// from 1 and never reach it).
const SELF_BLIT: TextureId = TextureId((u32::MAX >> 1) - 3);
/// A rect as the band an operation runs on sees it.
fn shift(rect: [i32; 4], dx: i32, dy: i32) -> [i32; 4] {
    [rect[0] - dx, rect[1] - dy, rect[2], rect[3]]
}

/// The temporary a scene's atlas uploads a part of a bitmap through.
const ATLAS_SCRATCH: TextureId = TextureId((u32::MAX >> 1) - 8);
/// Where an in-memory bitmap's pixels go while an operation runs on them.
const CPU_SCRATCH: TextureId = TextureId((u32::MAX >> 1) - 16);
/// Where an in-memory bitmap's pixels go when something samples it.
const CPU_SOURCE: TextureId = TextureId((u32::MAX >> 1) - 24);
/// Bitmap ids start here: far above the engine's own texture counter (which
/// counts up from 1) and below the scratch range.
const FIRST_BITMAP: i32 = 1 << 24;
/// Kept frames (Graphics.freeze, transition) live above the bitmaps.
use crate::atlas_codec::FIRST_KEEP;
/// What a texture may measure before the device is open: a small, safe
/// guess, so that an atlas built early is still one the device takes.
const UNKNOWN_MAX_TEXTURE: i32 = 1024;

/// One thing the engine asked for, in order.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Item {
    Quad(RenderQuad),
    /// Copy the frame so far into [`SNAPSHOT`].
    Snapshot,
    /// Draw into texture `id` (`width x height`, cleared first), or with
    /// `None` back onto the screen.
    Target(Option<(i32, u32, u32)>),
    /// Graphics.transition over the whole screen.
    Transition {
        frozen: i32,
        current: i32,
        map: i32,
        prog: f32,
        vague: f32,
    },
}

/// `MkxpzRenderQuad::bush` flag 8: sample linearly.
const FLAG_SMOOTH: u32 = 8;

/// A setting from the environment (`SUSANOO_RENDER_DUMP`) or, on Android,
/// from the matching system property (`debug.susanoo.render_dump`).
pub(crate) fn setting(name: &str) -> Option<String> {
    if let Ok(value) = std::env::var(format!("SUSANOO_{}", name.to_uppercase())) {
        return Some(value);
    }
    property(&format!("debug.susanoo.{name}"))
}

#[cfg(target_os = "android")]
fn property(name: &str) -> Option<String> {
    use std::ffi::{CString, c_char};
    unsafe extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
    }
    let name = CString::new(name).ok()?;
    // PROP_VALUE_MAX is 92 bytes, NUL included.
    let mut value = [0 as c_char; 92];
    // SAFETY: name is NUL-terminated; value has PROP_VALUE_MAX bytes.
    let length = unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr()) };
    if length <= 0 {
        return None;
    }
    let bytes: Vec<u8> = value[..length as usize].iter().map(|&c| c as u8).collect();
    String::from_utf8(bytes).ok()
}

#[cfg(not(target_os = "android"))]
fn property(_name: &str) -> Option<String> {
    None
}

/// The render mode: `debug.susanoo.render` / `SUSANOO_RENDER`, else the
/// default: `present`, the host's picture is the screen.
fn mode() -> String {
    setting("render").unwrap_or_else(|| "present".to_owned())
}

/// The graphics backends this run tries, in order: `debug.susanoo.gpu_backend`
/// / `SUSANOO_GPU_BACKEND` (`vulkan`, `gl`, `auto`, or a comma-separated list),
/// and Vulkan then OpenGL ES when unset. A typo is logged, not fatal.
pub(crate) fn backend_order() -> Vec<susanoo_render::gpu::Backend> {
    use susanoo_render::gpu::{DEFAULT_ORDER, parse_preference};
    match parse_preference(setting("gpu_backend").as_deref()) {
        Ok(order) => order,
        Err(error) => {
            crate::host::log(&format!("render: {error}; trying Vulkan, then OpenGL ES"));
            DEFAULT_ORDER.to_vec()
        }
    }
}

/// Whether this run should hand the engine [`HOST_RENDER`]. Only `off` says
/// no: the picture has to come from somewhere.
pub fn requested() -> bool {
    mode() != "off"
}

static PRESENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the player asked for the edge glow in the letterbox and pillarbox
/// bars. Default off: black bars are the old, cheapest picture.
static AMBILIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sets [`AMBILIGHT`] for the game this process is about to run (the settings
/// file is read by the window before the engine thread starts).
pub fn set_ambilight(enabled: bool) {
    AMBILIGHT.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the bars should carry the game's edge glow.
fn ambilight() -> bool {
    AMBILIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the window presents the host's picture
/// (the default). Only true once a driver has accepted a surface for the
/// window ([`attach`]).
pub fn presenting() -> bool {
    PRESENT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether this run was asked to present.
pub fn wants_presenting() -> bool {
    requested()
}

/// Whether a frame of the game actually reached a surface in this run: the
/// presenter's own answer (a swapchain image was acquired and presented), not
/// merely that the engine composed one. The engine-only Android host polls
/// this; the window's splash keeps its own, older flag.
static GAME_PRESENTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a frame of the game has been presented since the run started.
///
/// The engine-only Android host polls it through `engine_jni`; on the desktop
/// nobody reads it yet.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn game_presented() -> bool {
    GAME_PRESENTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Forgets the previous run's presented frame (a new game is starting).
pub fn reset_game_presented() {
    GAME_PRESENTED.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the screen is the host's alone. True as soon as a surface has been
/// accepted.
fn screen_on_host_now() -> bool {
    presenting()
}

/// The device the start-up probe opened, waiting for the first frame. Reusing
/// it is what keeps a start-up from building a device it then throws away: the
/// probe is the shadow's device, on the backend that accepted the window.
static PROBED: Mutex<Option<Gpu>> = Mutex::new(None);

/// Takes the probed device, if the start-up left one.
fn take_probed() -> Option<Gpu> {
    PROBED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take()
}

/// Keeps a probed device for the first frame and marks the run as presenting:
/// the probe already proved the backend can present on this run's target.
pub(crate) fn install_probed(gpu: Gpu) {
    *PROBED.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(gpu);
    PRESENT.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Marks the run as presenting when a native surface was accepted by a device
/// that was already open (see `main_surface::attach_owned`): the backend was
/// never checked against a window, so this says only that the picture has a
/// target, not that the driver accepted it. The first present logs a refusal.
#[cfg(target_os = "android")]
pub(crate) fn mark_presenting() {
    PRESENT.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether a device is open already: the probed one waiting for its first
/// frame, or the shadow's own.
#[cfg(target_os = "android")]
pub(crate) fn has_device() -> bool {
    // `state` before `PROBED`, the order `shadow` takes them in.
    if matches!(*state(), State::Open(_)) {
        return true;
    }
    PROBED
        .lock()
        .map(|probed| probed.is_some())
        .unwrap_or(false)
}

/// Opens a device on a thread of its own and returns what it gave, with a panic
/// there turned into a message. Adapter enumeration has thread affinity: it
/// happens on a thread that owns no device of its own (see [`shadow`]).
pub(crate) fn probe_on_thread<F>(name: &str, open: F) -> Result<Gpu, String>
where
    F: FnOnce() -> Result<Gpu, String> + Send + 'static,
{
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(open)
        .map(|thread| match thread.join() {
            Ok(result) => result,
            Err(panic) => {
                let message = panic
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_string());
                Err(format!("panic: {message}"))
            }
        })
        .unwrap_or_else(|err| Err(format!("spawn: {err}")))
}

/// The native (Android `SurfaceView`) target's handle is going away: drops the
/// swapchain and the handle reference the presenter held for it, under the
/// state lock and before `main_surface` releases the platform window. A stale
/// generation leaves a newer surface in place.
#[cfg(target_os = "android")]
pub(crate) fn native_detached(generation: u64) {
    let mut state = state();
    let State::Open(shadow) = &mut *state else {
        return;
    };
    if shadow.surface_key != Some(SurfaceKey(generation)) {
        return;
    }
    shadow.drop_surface();
}

/// The largest texture the device takes, even before the first frame.
pub fn max_texture() -> i32 {
    let mut state = state();
    // A frontend that takes frames from the frame sink (the libretro core) has
    // no start-up probe: its device would only open at the first frame, after
    // the game's scripts read `Bitmap.max_size` while loading and kept the
    // 1024 px guess (Infinite Fusion's tileset wrapper refuses its maps then).
    // Open the offscreen device now: it is the one the first frame opens.
    //
    // A standalone host of a WASI guest has the same start-up shape and the same
    // need for the real limit. While a surface attach is probing a device,
    // `shadow` refuses to open one of its own (see there), so this answers the
    // guess for the moment the probe runs and the real limit once it lands.
    if matches!(*state, State::Idle)
        && (crate::frame_sink::installed() || guest_host())
        && !probed_waiting()
    {
        let _ = shadow(&mut state);
    }
    state.texture_limit(&PROBED)
}

/// Whether the start-up probe left a device for the first frame.
fn probed_waiting() -> bool {
    PROBED
        .lock()
        .map(|probed| probed.is_some())
        .unwrap_or(false)
}

/// What a scene object asked the renderer to do to its textures (a
/// tilemap's atlas; `susanoo_scene::tilemap::AtlasOp`).
pub fn scene_atlas(ops: &[susanoo_scene::tilemap::AtlasOp]) {
    if ops.is_empty() {
        return;
    }
    let mut state = state();
    let Some(shadow) = shadow(&mut state) else {
        return;
    };
    for op in ops {
        shadow.scene_atlas_op(op);
    }
}

/// The engine finished a frame: show the host's picture of it. Answers whether
/// a picture actually reached the surface (before the first frame there is
/// none, and nothing is presented).
pub fn present() -> bool {
    let mut state = state();
    if let State::Open(shadow) = &mut *state {
        let presented = shadow.present_picture(true);
        if presented {
            GAME_PRESENTED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        return presented;
    }
    false
}

/* ---- a standalone host's picture of a WASI guest ----------------------- */

/// Whether the pictures in this process are a WASI guest's (`wasm_host`), not a
/// native engine's: the guest's frame boundary is the only presentation the
/// renderer gets, and a standalone host may ask for the last one to be shown
/// again ([`repaint_guest_frame`]).
static GUEST_HOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Marks the renderer as a WASI guest's host. `wasm_host::gpu::link` does this
/// when a host installs the guest's GPU imports, which is where the renderer is
/// taken over; the native engine's Android path never sets it.
#[cfg(feature = "wasm-host")]
pub(crate) fn mark_guest_host() {
    GUEST_HOST.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the pictures in this process come from a WASI guest.
pub fn guest_host() -> bool {
    GUEST_HOST.load(std::sync::atomic::Ordering::Relaxed)
}

/// The guest finished a frame and asks to show it: `susanoo_gpu::frame_present`
/// on a standalone host.
///
/// The picture goes from the renderer's own device to the platform surface, in
/// the same present the native engine uses (`present`); nothing is read back
/// into CPU memory. A host with no platform surface — the libretro core, the
/// developer `run_guest` tool — gets `false`: it pulls the picture from the
/// frame sink instead (`capture_screen_rgba`), exactly as before.
pub fn present_guest_frame() -> bool {
    present()
}

/// The platform target the last picture reached. A repaint is due when the
/// attached target is not this one: a new surface, or a new size on the same
/// generation (a rotation).
#[derive(Clone, Copy, PartialEq, Eq)]
struct SurfaceShown {
    generation: u64,
    size: (u32, u32),
}

/// Whether the picture has to be put on `target` again: there is a composed
/// picture and the target is not the one that already carries it.
fn repaint_due(shown: Option<SurfaceShown>, target: SurfaceShown, composed: bool) -> bool {
    composed && shown != Some(target)
}

/// The decision [`surface_renewed`] and [`repaint_guest_frame`] share, against
/// the live attachment.
#[cfg(target_os = "android")]
fn presentation_due(shadow: &Shadow) -> bool {
    let Some(target) = present_source() else {
        return false;
    };
    repaint_due(
        shadow.shown,
        SurfaceShown {
            generation: target.generation,
            size: target.size,
        },
        shadow.target.is_some(),
    )
}

/// No platform surface exists off Android, so the picture is never renewed.
#[cfg(not(target_os = "android"))]
fn presentation_due(_shadow: &Shadow) -> bool {
    false
}

/// Whether the platform surface the guest presents into was replaced or
/// resized since the last picture reached it (`surfaceCreated` after
/// `surfaceDestroyed`, or a rotation): the host should show the last picture
/// again with [`repaint_guest_frame`]. False when nothing has been composed
/// yet, so a host can poll this without a picture at all.
///
/// This is a cheap question — it takes the renderer's and the surface's locks
/// but does no GPU work — and a host may ask it at its own pace.
pub fn surface_renewed() -> bool {
    let state = state();
    match &*state {
        State::Open(shadow) => presentation_due(shadow),
        _ => false,
    }
}

/// Shows the picture the guest last composed on the platform surface again,
/// after the surface came back or changed size ([`surface_renewed`]).
///
/// The host calls this; the guest is not involved and is not stepped. It is
/// idempotent: nothing happens when no picture was composed, when there is no
/// native surface, or when that surface already carries the picture, so at most
/// one picture is presented per surface change. The picture travels from the
/// renderer's device to the surface — no CPU readback.
///
/// A host that runs a native engine instead of a guest is not affected: this
/// answers `false` there, because the native engine's own frame cycle presents
/// the next picture and would only be doubled.
pub fn repaint_guest_frame() -> bool {
    if !guest_host() {
        return false;
    }
    let mut state = state();
    let State::Open(shadow) = &mut *state else {
        return false;
    };
    if !presentation_due(shadow) {
        return false;
    }
    let presented = shadow.present_picture(true);
    if presented {
        GAME_PRESENTED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    presented
}

/// The picture the engine just composed, as RGBA rows top first, into `out`
/// (which it replaces), with its size.
///
/// This is what a host that pulls the frames itself reads (`frame_sink.rs`,
/// the libretro core): the picture the window would have been shown, read back
/// from the game screen's own target. `None` before the first frame or when
/// the renderer has no device.
pub fn capture_screen_rgba(out: &mut Vec<u8>) -> Option<(u32, u32)> {
    let mut state = state();
    let State::Open(shadow) = &mut *state else {
        return None;
    };
    let target = shadow.target.as_ref()?;
    let pixels = target.read_rgba(&shadow.gpu);
    if pixels.is_empty() {
        return None;
    }
    *out = pixels;
    Some((target.width, target.height))
}

/// What a swapchain belongs to: the native `SurfaceView` surface and its
/// generation. A different key means the old swapchain presents into a target
/// that is gone and a new one must be made.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SurfaceKey(u64);

/// Where the next picture goes, if it has a target at all: Android's native
/// game surface.
#[cfg(target_os = "android")]
fn present_source() -> Option<crate::main_surface::Target> {
    crate::main_surface::target()
}

/// What a frame is drawn with, once a device is open.
struct Shadow {
    /// The window's surface, when presenting. Declared before the device:
    /// fields drop in order, so a swapchain never outlives the device and the
    /// instance it was made from.
    surface: Option<susanoo_render::WindowSurface>,
    /// The target `surface` belongs to, when one exists.
    surface_key: Option<SurfaceKey>,
    /// The target the last picture reached, once one did: a surface that is not
    /// this one (or the same generation at a new size) is missing the picture
    /// and gets it again from [`repaint_guest_frame`].
    shown: Option<SurfaceShown>,
    /// A target whose swapchain could not be made: not retried until the
    /// target changes, so a refusal is one log line and not one per frame.
    surface_failed: Option<SurfaceKey>,
    /// The native (Android) window `surface` presents into. Declared after
    /// `surface`, so the swapchain is dropped before the reference it was made
    /// from; the presenter keeps it for as long as the swapchain exists, which
    /// is what makes `detach` safe while the platform collects the surface.
    #[cfg(target_os = "android")]
    native: Option<std::sync::Arc<crate::main_surface::NativeWindow>>,
    gpu: Gpu,
    renderer: Renderer,
    transition: Transition,
    bitmap_blend: BitmapBlend,
    bitmap_filter: BitmapFilter,
    textures: HashMap<TextureId, Texture>,
    /// Bitmaps too big for one texture: their pixels are here.
    cpu: HashMap<i32, CpuImage>,
    /// The id the next bitmap gets.
    next_bitmap: i32,
    /// Bitmap operations mirrored so far (logged now and then).
    ops: u64,
    target: Option<Target>,
    size: (u32, u32),
    frame: Vec<Item>,
}

enum State {
    /// Nothing tried yet.
    Idle,
    Open(Box<Shadow>),
    /// The device could not be opened; the shadow is off for this run.
    Off,
}

impl State {
    fn texture_limit(&self, probed: &Mutex<Option<Gpu>>) -> i32 {
        let limit = |gpu: &Gpu| gpu.device.limits().max_texture_dimension_2d as i32;
        match self {
            Self::Open(shadow) => limit(&shadow.gpu),
            // Ruby scripts can cache Bitmap.max_size while loading, before
            // the shadow takes ownership of Android's already-open device.
            Self::Idle => probed
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .as_ref()
                .map_or(UNKNOWN_MAX_TEXTURE, limit),
            Self::Off => UNKNOWN_MAX_TEXTURE,
        }
    }
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

fn state() -> MutexGuard<'static, State> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn guarded<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// The open shadow, opening the device on first use.
fn shadow(state: &mut State) -> Option<&mut Shadow> {
    if matches!(state, State::Idle) {
        // A surface attach is probing a device for a window it has claimed: that
        // device is the one proved to present there (Vulkan first, OpenGL ES
        // when Vulkan cannot), so no second one may be opened meanwhile. The
        // call is skipped rather than waited on — the probe is another thread
        // and may take a while on a cold driver — and the next frame after it
        // lands uses its device. A probe that fails leaves no claim and the
        // next frame opens the offscreen device as before.
        if crate::main_surface::attaching() {
            return None;
        }
        // The device the start-up probe opened comes first: it already proved
        // it can present on this window, and reusing it means a start-up
        // opens exactly one device and drops none. Without a probe (a
        // headless run) the device is opened here, on a thread of its own:
        // this runs on the engine's render thread, whose own device a second
        // adapter (even one only enumerated) would unbind.
        let opened = match take_probed() {
            Some(gpu) => Some(Ok(gpu)),
            None => std::thread::Builder::new()
                .name("susanoo-render-open".into())
                .spawn(Gpu::new)
                .ok()
                .and_then(|thread| thread.join().ok()),
        };
        let Some(opened) = opened else {
            crate::host::log("render: the device thread failed; shadow off");
            *state = State::Off;
            return None;
        };
        *state = match opened {
            Ok(gpu) => {
                crate::host::log(&format!("render: shadow on {}", gpu.info.summary()));
                let renderer = Renderer::new(&gpu, 1024);
                let mut textures = HashMap::new();
                textures.insert(
                    texture_id(WHITE),
                    Texture::from_rgba(&gpu, 1, 1, &[255; 4], Filter::Nearest),
                );
                let transition = Transition::new(&gpu);
                let bitmap_blend = BitmapBlend::new(&gpu);
                let bitmap_filter = BitmapFilter::new(&gpu);
                State::Open(Box::new(Shadow {
                    surface: None,
                    surface_key: None,
                    shown: None,
                    surface_failed: None,
                    #[cfg(target_os = "android")]
                    native: None,
                    gpu,
                    renderer,
                    transition,
                    bitmap_blend,
                    bitmap_filter,
                    ops: 0,
                    textures,
                    cpu: HashMap::new(),
                    next_bitmap: FIRST_BITMAP,
                    target: None,
                    size: (0, 0),
                    frame: Vec::new(),
                }))
            }
            Err(err) => {
                crate::host::log(&format!("render: no device for the shadow: {err}"));
                State::Off
            }
        };
    }
    match state {
        State::Open(shadow) => Some(shadow),
        _ => None,
    }
}

unsafe extern "C" fn begin_frame(_user: *mut c_void, width: c_int, height: c_int) {
    guarded((), || {
        let mut state = state();
        let Some(shadow) = shadow(&mut state) else {
            return;
        };
        shadow.frame.clear();
        shadow.size = (width.max(0) as u32, height.max(0) as u32);
    });
}

unsafe extern "C" fn end_frame(_user: *mut c_void) {
    guarded((), || {
        let mut state = state();
        let Some(shadow) = shadow(&mut state) else {
            return;
        };
        shadow.draw_frame();
    });
}

unsafe extern "C" fn upload_texture(
    _user: *mut c_void,
    id: c_int,
    width: c_int,
    height: c_int,
    rgba: *const u8,
) {
    guarded((), || {
        if width <= 0 || height <= 0 || id <= 0 {
            return;
        }
        let mut state = state();
        let Some(shadow) = shadow(&mut state) else {
            return;
        };
        let (width, height) = (width as u32, height as u32);
        // NULL pixels: a transparent texture (a new, empty bitmap).
        let texture = if rgba.is_null() {
            Texture::empty(&shadow.gpu, width, height)
        } else {
            // SAFETY: the caller passes width * height * 4 bytes (the old host ABI).
            let pixels =
                unsafe { std::slice::from_raw_parts(rgba, width as usize * height as usize * 4) };
            Texture::from_rgba(&shadow.gpu, width, height, pixels, Filter::Nearest)
        };
        shadow.textures.insert(texture_id(id), texture);
    });
}

unsafe extern "C" fn free_texture(_user: *mut c_void, id: c_int) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state()
            && id > 0
        {
            shadow.textures.remove(&texture_id(id));
        }
    });
}

/* ---- the scene's clip -------------------------------------------------- */

/// The pushed viewport rectangles, innermost last.
static CLIPS: std::sync::Mutex<Vec<[i32; 4]>> = std::sync::Mutex::new(Vec::new());

unsafe extern "C" fn push_clip(_user: *mut c_void, x: c_int, y: c_int, w: c_int, h: c_int) {
    guarded((), || {
        CLIPS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push([x, y, w, h]);
    });
}

unsafe extern "C" fn pop_clip(_user: *mut c_void) {
    guarded((), || {
        CLIPS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .pop();
    });
}

/// Narrows a quad's clip to the scene's, as `HostRender::submit` did: a quad
/// with a clip of its own is intersected with the innermost one, a quad with
/// neither gets none, and a quad with only its own keeps it.
fn narrow_clip(clip: [i32; 4], scene: Option<[i32; 4]>) -> [i32; 4] {
    let own = clip[2] > 0 && clip[3] > 0;
    match scene {
        Some([bx, by, bw, bh]) => {
            if !own {
                return [bx, by, bw, bh];
            }
            let x = bx.max(clip[0]);
            let y = by.max(clip[1]);
            let right = (bx + bw).min(clip[0] + clip[2]);
            let bottom = (by + bh).min(clip[1] + clip[3]);
            [x, y, (right - x).max(0), (bottom - y).max(0)]
        }
        None if own => clip,
        None => [0, 0, -1, -1],
    }
}

unsafe extern "C" fn draw_quad(_user: *mut c_void, quad: *const RenderQuad) {
    guarded((), || {
        if quad.is_null() {
            return;
        }
        let scene = CLIPS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .last()
            .copied();
        if let State::Open(shadow) = &mut *state() {
            // SAFETY: the caller passes one valid quad (the old host ABI).
            let mut quad = unsafe { *quad };
            quad.clip = narrow_clip(quad.clip, scene);
            shadow.frame.push(Item::Quad(quad));
        }
    });
}

unsafe extern "C" fn begin_target(_user: *mut c_void, id: c_int, width: c_int, height: c_int) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state()
            && id > 0
            && width > 0
            && height > 0
        {
            shadow
                .frame
                .push(Item::Target(Some((id, width as u32, height as u32))));
        }
    });
}

unsafe extern "C" fn end_target(_user: *mut c_void) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state() {
            shadow.frame.push(Item::Target(None));
        }
    });
}

unsafe extern "C" fn keep_frame(_user: *mut c_void, id: c_int) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state()
            && id > 0
        {
            shadow.copy_screen_into(texture_id(id));
        }
    });
}

unsafe extern "C" fn transition(
    _user: *mut c_void,
    frozen: c_int,
    current: c_int,
    map: c_int,
    prog: f32,
    vague: f32,
) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state() {
            shadow.frame.push(Item::Transition {
                frozen,
                current,
                map,
                prog,
                vague,
            });
        }
    });
}

/// Reads four values from the engine.
///
/// # Safety
/// `ptr` must be NULL or point at four values.
unsafe fn four<T: Copy + Default>(ptr: *const T) -> [T; 4] {
    if ptr.is_null() {
        return [T::default(); 4];
    }
    // SAFETY: as documented.
    unsafe { [*ptr, *ptr.add(1), *ptr.add(2), *ptr.add(3)] }
}

unsafe extern "C" fn bitmap_fill(
    _user: *mut c_void,
    dst: c_int,
    rect: *const c_int,
    rgba: *const f32,
) {
    guarded((), || {
        // SAFETY: the caller passes four ints and four floats (the old host ABI).
        let (rect, rgba) = unsafe { (four(rect), four(rgba)) };
        if let State::Open(shadow) = &mut *state() {
            shadow.op_on(dst, |s, id, dx, dy| {
                s.bitmap_fill(id, shift(rect, dx, dy), rgba)
            });
        }
    });
}

unsafe extern "C" fn bitmap_copy(
    _user: *mut c_void,
    dst: c_int,
    dst_rect: *const f32,
    src: c_int,
    src_rect: *const f32,
    smooth: c_int,
) {
    guarded((), || {
        // SAFETY: the caller passes four floats each (the old host ABI).
        let (dst_rect, src_rect) = unsafe { (four(dst_rect), four(src_rect)) };
        if let State::Open(shadow) = &mut *state() {
            shadow.op_on(dst, |s, id, dx, dy| {
                let mut dst_rect = dst_rect;
                dst_rect[0] -= dx as f32;
                dst_rect[1] -= dy as f32;
                s.bitmap_copy(id, dst_rect, src, src_rect, smooth != 0)
            });
        }
    });
}

unsafe extern "C" fn bitmap_blend(
    _user: *mut c_void,
    dst: c_int,
    dst_rect: *const f32,
    src: c_int,
    src_rect: *const f32,
    opacity: f32,
    smooth: c_int,
) {
    guarded((), || {
        // SAFETY: the caller passes four floats each (the old host ABI).
        let (dst_rect, src_rect) = unsafe { (four(dst_rect), four(src_rect)) };
        if let State::Open(shadow) = &mut *state() {
            shadow.op_on(dst, |shadow, id, dx, dy| {
                shadow.ops += 1;
                let mut dst_rect = dst_rect;
                dst_rect[0] -= dx as f32;
                dst_rect[1] -= dy as f32;
                shadow.bitmap_blend_into(id, dst_rect, src, src_rect, opacity, smooth != 0);
            });
        }
    });
}

unsafe extern "C" fn bitmap_gradient(
    _user: *mut c_void,
    dst: c_int,
    rect: *const c_int,
    c1: *const f32,
    c2: *const f32,
    vertical: c_int,
) {
    guarded((), || {
        // SAFETY: the caller passes four ints and four floats twice.
        let (rect, c1, c2) = unsafe { (four(rect), four(c1), four(c2)) };
        if let State::Open(shadow) = &mut *state() {
            shadow.op_on(dst, |s, id, dx, dy| {
                s.bitmap_gradient(id, shift(rect, dx, dy), c1, c2, vertical != 0)
            });
        }
    });
}

unsafe extern "C" fn bitmap_hue(_user: *mut c_void, dst: c_int, adjust: f32) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state() {
            shadow.op_on(dst, |shadow, id, _, _| {
                shadow.ops += 1;
                if let Some(texture) = shadow.textures.get(&texture_id(id)) {
                    shadow.bitmap_filter.hue(&shadow.gpu, texture, adjust);
                }
            });
        }
    });
}

unsafe extern "C" fn bitmap_blur(_user: *mut c_void, dst: c_int) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state() {
            shadow.op_on(dst, |shadow, id, _, _| {
                shadow.ops += 1;
                if let Some(texture) = shadow.textures.get(&texture_id(id)) {
                    shadow.bitmap_filter.blur(&shadow.gpu, texture);
                }
            });
        }
    });
}

unsafe extern "C" fn bitmap_radial_blur(
    _user: *mut c_void,
    dst: c_int,
    angle: c_int,
    divisions: c_int,
) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state() {
            shadow.op_on(dst, |s, id, _, _| {
                s.bitmap_radial_blur(id, angle, divisions)
            });
        }
    });
}

unsafe extern "C" fn screen_on_host(_user: *mut c_void) -> c_int {
    guarded(0, || c_int::from(screen_on_host_now()))
}

unsafe extern "C" fn read_texture_into(
    _user: *mut c_void,
    id: c_int,
    width: c_int,
    height: c_int,
    rgba: *mut u8,
) -> c_int {
    guarded(0, || {
        if rgba.is_null() || width <= 0 || height <= 0 {
            return 0;
        }
        let State::Open(shadow) = &mut *state() else {
            return 0;
        };
        let Some(texture) = shadow.textures.get(&texture_id(id)) else {
            return 0;
        };
        if (texture.width, texture.height) != (width as u32, height as u32) {
            return 0;
        }
        let pixels = read_texture(&shadow.gpu, texture);
        let len = width as usize * height as usize * 4;
        if pixels.len() != len {
            return 0;
        }
        // SAFETY: the caller passes width * height * 4 writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), rgba, len) };
        1
    })
}

/// A new bitmap (`MkxpzHostRender::bitmapCreate`).
unsafe extern "C" fn bitmap_create(
    _user: *mut c_void,
    width: c_int,
    height: c_int,
    rgba: *const u8,
    in_memory: c_int,
) -> c_int {
    guarded(0, || {
        let mut state = state();
        let Some(shadow) = shadow(&mut state) else {
            return 0;
        };
        shadow.bitmap_create(width, height, rgba, in_memory != 0)
    })
}

/// A bitmap's pixels are gone (`MkxpzHostRender::bitmapFree`).
unsafe extern "C" fn bitmap_free(_user: *mut c_void, id: c_int) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state() {
            shadow.bitmap_free(id);
        }
    });
}

/// A bitmap's size (`bitmapSize`); 0 for an id that is not a bitmap.
unsafe extern "C" fn bitmap_size(
    _user: *mut c_void,
    id: c_int,
    width: *mut c_int,
    height: *mut c_int,
) -> c_int {
    guarded(0, || {
        let State::Open(shadow) = &*state() else {
            return 0;
        };
        let Some((w, h)) = shadow.bitmap_size(id) else {
            return 0;
        };
        if !width.is_null() {
            // SAFETY: the caller passes writable pointers (the old host ABI).
            unsafe { width.write(w as c_int) };
        }
        if !height.is_null() {
            // SAFETY: as above.
            unsafe { height.write(h as c_int) };
        }
        1
    })
}

/// The texture to draw a bitmap with, or 0 when it has none (`bitmapTexture`).
unsafe extern "C" fn bitmap_texture(_user: *mut c_void, id: c_int) -> c_int {
    guarded(0, || match &*state() {
        State::Open(shadow) => shadow.bitmap_texture(id),
        _ => 0,
    })
}

/// A bitmap's pixels in memory, when that is where they are (`bitmapPixels`):
/// they belong to the host and live as long as the bitmap does.
unsafe extern "C" fn bitmap_pixels(
    _user: *mut c_void,
    id: c_int,
    data: *mut *mut u8,
    width: *mut c_int,
    height: *mut c_int,
) -> c_int {
    guarded(0, || {
        let State::Open(shadow) = &mut *state() else {
            return 0;
        };
        let Some(image) = shadow.bitmap_pixels(id) else {
            return 0;
        };
        if !data.is_null() {
            // SAFETY: the caller passes a writable pointer (the old host ABI).
            unsafe { data.write(image.pixels.as_mut_ptr()) };
        }
        if !width.is_null() {
            // SAFETY: as above.
            unsafe { width.write(image.width as c_int) };
        }
        if !height.is_null() {
            // SAFETY: as above.
            unsafe { height.write(image.height as c_int) };
        }
        1
    })
}

/// Every pixel of a bitmap (`bitmapRead`): width * height * 4 bytes, rows top
/// first, as RGSS counts.
unsafe extern "C" fn bitmap_read(_user: *mut c_void, id: c_int, rgba: *mut u8) -> c_int {
    guarded(0, || {
        if rgba.is_null() {
            return 0;
        }
        let State::Open(shadow) = &mut *state() else {
            return 0;
        };
        let Some((width, height)) = shadow.bitmap_size(id) else {
            return 0;
        };
        let size = (width as usize) * (height as usize) * 4;
        // SAFETY: the caller passes that many writable bytes (the old host ABI).
        let out = unsafe { std::slice::from_raw_parts_mut(rgba, size) };
        c_int::from(shadow.bitmap_read(id, out))
    })
}

/// Replaces every pixel of a bitmap (`bitmapWrite`).
unsafe extern "C" fn bitmap_write_fn(_user: *mut c_void, id: c_int, rgba: *const u8) -> c_int {
    guarded(0, || {
        if rgba.is_null() {
            return 0;
        }
        let State::Open(shadow) = &mut *state() else {
            return 0;
        };
        let Some((width, height)) = shadow.bitmap_size(id) else {
            return 0;
        };
        let size = (width as usize) * (height as usize) * 4;
        // SAFETY: the caller passes that many bytes (the old host ABI).
        let pixels = unsafe { std::slice::from_raw_parts(rgba, size) };
        c_int::from(shadow.bitmap_write(id, pixels))
    })
}

/// The biggest texture the device takes: a bitmap larger than this keeps its
/// pixels in memory (`maxTexSize`).
unsafe extern "C" fn max_texture_size(_user: *mut c_void) -> c_int {
    max_texture()
}

unsafe extern "C" fn snapshot(_user: *mut c_void) {
    guarded((), || {
        if let State::Open(shadow) = &mut *state() {
            shadow.frame.push(Item::Snapshot);
        }
    });
}

/// RGSS's blend mode for `MKXPZ_RENDER_*`.
fn blend_mode(blend: i32) -> BlendMode {
    match blend {
        0 => BlendMode::KeepDestAlpha,
        2 => BlendMode::Addition,
        3 => BlendMode::Substraction,
        4 => BlendMode::ToneAdd,
        5 => BlendMode::ToneSubtract,
        6 => BlendMode::Replace,
        _ => BlendMode::Normal,
    }
}

/// A quad's clip as a scissor rectangle inside a `size` target: `None` for
/// no clip, an empty rectangle when the clip lies wholly outside.
fn scissor(clip: [i32; 4], size: (u32, u32)) -> Option<[u32; 4]> {
    let [x, y, w, h] = clip;
    if w < 0 {
        return None;
    }
    let (sw, sh) = (size.0 as i64, size.1 as i64);
    let x0 = (x as i64).clamp(0, sw);
    let y0 = (y as i64).clamp(0, sh);
    let x1 = (x as i64 + w as i64).clamp(0, sw);
    let y1 = (y as i64 + h as i64).clamp(0, sh);
    Some([
        x0 as u32,
        y0 as u32,
        (x1 - x0).max(0) as u32,
        (y1 - y0).max(0) as u32,
    ])
}

/// Runs of consecutive quads sharing a blend mode and clip: each is one pass,
/// in paint order. A snapshot or a change of target is a run of its own (an
/// empty range at its index), so passes before it are drawn before it.
fn passes(frame: &[Item]) -> Vec<std::ops::Range<usize>> {
    let key = |item: &Item| match item {
        Item::Quad(quad) => Some((quad.blend, quad.clip)),
        Item::Snapshot | Item::Target(_) | Item::Transition { .. } => None,
    };
    let mut runs = Vec::new();
    let mut start = 0;
    while start < frame.len() {
        let Some(first) = key(&frame[start]) else {
            runs.push(start..start);
            start += 1;
            continue;
        };
        let mut end = start + 1;
        while end < frame.len() && key(&frame[end]) == Some(first) {
            end += 1;
        }
        runs.push(start..end);
        start = end;
    }
    runs
}

/// A texture's pixels, RGBA rows top first.
fn read_texture(gpu: &Gpu, texture: &Texture) -> Vec<u8> {
    use susanoo_render::wgpu;
    let (width, height) = (texture.width, texture.height);
    let row = width * 4;
    let padded =
        row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("bitmap check"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("bitmap check"),
        });
    encoder.copy_texture_to_buffer(
        texture.texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let Ok(mapped) = slice.get_mapped_range() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity((row * height) as usize);
    for line in mapped.chunks(padded as usize).take(height as usize) {
        out.extend_from_slice(&line[..row as usize]);
    }
    drop(mapped);
    buffer.unmap();
    out
}

/// Safe engine-object access to the renderer's bitmap storage. Algorithms
/// live in bitmap_host; these functions only move pixels or submit GPU work.
pub(crate) mod bitmap_api {
    use super::*;
    pub fn create(w: i32, h: i32, pixels: Option<&[u8]>, cpu: bool) -> i32 {
        if w <= 0 || h <= 0 || pixels.is_some_and(|p| p.len() != w as usize * h as usize * 4) {
            return 0;
        }
        unsafe {
            bitmap_create(
                std::ptr::null_mut(),
                w,
                h,
                pixels.map_or(std::ptr::null(), |p| p.as_ptr()),
                cpu as i32,
            )
        }
    }
    pub fn free(id: i32) {
        unsafe { bitmap_free(std::ptr::null_mut(), id) }
    }
    pub fn size(id: i32) -> [i32; 2] {
        let (mut w, mut h) = (0, 0);
        unsafe {
            bitmap_size(std::ptr::null_mut(), id, &mut w, &mut h);
        }
        [w, h]
    }
    pub fn texture(id: i32) -> i32 {
        unsafe { bitmap_texture(std::ptr::null_mut(), id) }
    }
    pub fn pixels(id: i32) -> *mut u8 {
        let (mut data, mut w, mut h) = (std::ptr::null_mut(), 0, 0);
        unsafe {
            bitmap_pixels(std::ptr::null_mut(), id, &mut data, &mut w, &mut h);
        }
        data
    }
    pub fn read(id: i32) -> Vec<u8> {
        let [w, h] = size(id);
        let mut out = vec![0; w.max(0) as usize * h.max(0) as usize * 4];
        if !out.is_empty() {
            unsafe {
                bitmap_read(std::ptr::null_mut(), id, out.as_mut_ptr());
            }
        }
        out
    }
    pub fn write(id: i32, p: &[u8]) -> bool {
        let [w, h] = size(id);
        if p.len() != w.max(0) as usize * h.max(0) as usize * 4 {
            return false;
        }
        unsafe { bitmap_write_fn(std::ptr::null_mut(), id, p.as_ptr()) != 0 }
    }
    pub fn fill(id: i32, r: [i32; 4], c: [f32; 4]) {
        unsafe { bitmap_fill(std::ptr::null_mut(), id, r.as_ptr(), c.as_ptr()) }
    }
    pub fn gradient(id: i32, r: [i32; 4], a: [f32; 4], b: [f32; 4], vertical: bool) {
        unsafe {
            bitmap_gradient(
                std::ptr::null_mut(),
                id,
                r.as_ptr(),
                a.as_ptr(),
                b.as_ptr(),
                vertical as i32,
            )
        }
    }
    pub fn copy(dst: i32, d: [f32; 4], src: i32, s: [f32; 4], smooth: bool) {
        unsafe {
            bitmap_copy(
                std::ptr::null_mut(),
                dst,
                d.as_ptr(),
                src,
                s.as_ptr(),
                smooth as i32,
            )
        }
    }
    pub fn blend(dst: i32, d: [f32; 4], src: i32, s: [f32; 4], opacity: f32, smooth: bool) {
        unsafe {
            bitmap_blend(
                std::ptr::null_mut(),
                dst,
                d.as_ptr(),
                src,
                s.as_ptr(),
                opacity,
                smooth as i32,
            )
        }
    }
    pub fn hue(id: i32, h: f32) {
        unsafe { bitmap_hue(std::ptr::null_mut(), id, h) }
    }
    pub fn blur(id: i32) {
        unsafe { bitmap_blur(std::ptr::null_mut(), id) }
    }
    pub fn radial(id: i32, a: i32, n: i32) {
        unsafe { bitmap_radial_blur(std::ptr::null_mut(), id, a, n) }
    }
    pub fn keep(id: i32) {
        unsafe { keep_frame(std::ptr::null_mut(), id) }
    }
    /// A fresh texture id for a kept frame (Graphics.freeze/transition).
    pub fn keep_slot() -> i32 {
        use std::sync::atomic::{AtomicI32, Ordering};
        static NEXT: AtomicI32 = AtomicI32::new(FIRST_KEEP);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }
    pub fn limit() -> i32 {
        max_texture()
    }
}

/// A bitmap too big for one texture: its pixels, and their size.
struct CpuImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Shadow {
    /// A new bitmap: a texture, or — when it is bigger than the device's
    /// largest one — an image in memory. `rgba` is `width * height * 4`
    /// bytes, or NULL for a transparent bitmap.
    fn bitmap_create(&mut self, width: i32, height: i32, rgba: *const u8, in_memory: bool) -> i32 {
        if width <= 0 || height <= 0 {
            return 0;
        }
        let (width, height) = (width as u32, height as u32);
        let size = (width as usize) * (height as usize) * 4;
        // SAFETY: the caller passes that many bytes, or NULL (the old host ABI).
        let pixels = (!rgba.is_null()).then(|| unsafe { std::slice::from_raw_parts(rgba, size) });
        let id = self.next_bitmap;
        self.next_bitmap += 1;

        let limit = self.gpu.device.limits().max_texture_dimension_2d;
        let accepted = self
            .gpu
            .adapter
            .limits()
            .max_texture_dimension_2d
            .min(limit);
        if !in_memory && width <= accepted && height <= accepted {
            let texture = match pixels {
                Some(pixels) => {
                    Texture::from_rgba(&self.gpu, width, height, pixels, Filter::Nearest)
                }
                None => Texture::empty(&self.gpu, width, height),
            };
            self.textures.insert(texture_id(id), texture);
        } else {
            let mut bytes = vec![0u8; size];
            if let Some(pixels) = pixels {
                bytes.copy_from_slice(pixels);
            }
            self.cpu.insert(
                id,
                CpuImage {
                    width,
                    height,
                    pixels: bytes,
                },
            );
        }
        id
    }

    /// A bitmap's id is gone: so are its pixels, wherever they were.
    fn bitmap_free(&mut self, id: i32) {
        self.textures.remove(&texture_id(id));
        self.cpu.remove(&id);
    }

    /// A bitmap's size, or `None` for an id that is not one of ours.
    fn bitmap_size(&self, id: i32) -> Option<(u32, u32)> {
        if let Some(texture) = self.textures.get(&texture_id(id)) {
            return Some((texture.width, texture.height));
        }
        self.cpu.get(&id).map(|image| (image.width, image.height))
    }

    /// The texture to draw a bitmap with, or 0 when it has none (too big).
    fn bitmap_texture(&self, id: i32) -> i32 {
        let known = self.textures.contains_key(&texture_id(id)) || self.cpu.contains_key(&id);
        if known && !self.cpu.contains_key(&id) {
            id
        } else {
            0
        }
    }

    /// A bitmap's pixels in memory, when that is where they are.
    fn bitmap_pixels(&mut self, id: i32) -> Option<&mut CpuImage> {
        self.cpu.get_mut(&id)
    }

    /// Reads every pixel of a bitmap.
    fn bitmap_read(&mut self, id: i32, out: &mut [u8]) -> bool {
        let Some((width, height)) = self.bitmap_size(id) else {
            return false;
        };
        let size = (width as usize) * (height as usize) * 4;
        if out.len() != size {
            return false;
        }
        if let Some(image) = self.cpu.get(&id) {
            out.copy_from_slice(&image.pixels);
            return true;
        }
        let Some(texture) = self.textures.get(&texture_id(id)) else {
            return false;
        };
        let pixels = read_texture(&self.gpu, texture);
        if pixels.len() != size {
            return false;
        }
        out.copy_from_slice(&pixels);
        true
    }

    /// Replaces every pixel of a bitmap.
    fn bitmap_write(&mut self, id: i32, rgba: &[u8]) -> bool {
        let Some((width, height)) = self.bitmap_size(id) else {
            return false;
        };
        if rgba.len() != (width as usize) * (height as usize) * 4 {
            return false;
        }
        if let Some(image) = self.cpu.get_mut(&id) {
            image.pixels.copy_from_slice(rgba);
            return true;
        }
        if let Some(texture) = self.textures.get(&texture_id(id)) {
            self.gpu.queue.write_texture(
                susanoo_render::wgpu::TexelCopyTextureInfo {
                    texture: &texture.texture,
                    mip_level: 0,
                    origin: susanoo_render::wgpu::Origin3d::ZERO,
                    aspect: susanoo_render::wgpu::TextureAspect::All,
                },
                rgba,
                susanoo_render::wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                susanoo_render::wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            return true;
        }
        false
    }

    /// Process a CPU bitmap in tiles that fit the device. The one-pixel
    /// border supplies blur's neighbours; only each tile's interior is
    /// committed. Keep the original image unchanged until every tile is
    /// finished, so self-blits and filters always sample the same snapshot.
    /// `op` receives the scratch id and its origin in the full bitmap.
    fn op_on(&mut self, id: i32, mut op: impl FnMut(&mut Self, i32, i32, i32)) {
        let Some(image) = self.cpu.get(&id) else {
            op(self, id, 0, 0);
            return;
        };
        let (width, height) = (image.width, image.height);
        let mut output = image.pixels.clone();
        let limit = self.gpu.device.limits().max_texture_dimension_2d;
        let step = limit.saturating_sub(2).max(1);
        for y in (0..height).step_by(step as usize) {
            for x in (0..width).step_by(step as usize) {
                let end_x = x.saturating_add(step).min(width);
                let end_y = y.saturating_add(step).min(height);
                let x0 = x.saturating_sub(1);
                let y0 = y.saturating_sub(1);
                let x1 = end_x.saturating_add(1).min(width);
                let y1 = end_y.saturating_add(1).min(height);
                let image = &self.cpu[&id];
                let mut pixels = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize * 4);
                for row in y0..y1 {
                    let start = (row as usize * width as usize + x0 as usize) * 4;
                    pixels.extend_from_slice(&image.pixels[start..start + (x1 - x0) as usize * 4]);
                }
                let texture =
                    Texture::from_rgba(&self.gpu, x1 - x0, y1 - y0, &pixels, Filter::Nearest);
                self.textures.insert(CPU_SCRATCH, texture);
                op(self, CPU_SCRATCH.0 as i32, x0 as i32, y0 as i32);
                let texture = self.textures.remove(&CPU_SCRATCH).expect("scratch tile");
                let back = read_texture(&self.gpu, &texture);
                if back.len() != pixels.len() {
                    return;
                }
                for row in y..end_y {
                    let src = (((row - y0) * (x1 - x0) + x - x0) as usize) * 4;
                    let dst = (row as usize * width as usize + x as usize) * 4;
                    let bytes = (end_x - x) as usize * 4;
                    output[dst..dst + bytes].copy_from_slice(&back[src..src + bytes]);
                }
            }
        }
        self.cpu
            .get_mut(&id)
            .expect("bitmap being processed")
            .pixels
            .copy_from_slice(&output);
    }

    /// One quad drawn at once into texture `dst`, replacing what is there.
    fn replace_into(
        &mut self,
        dst: i32,
        sampled: TextureId,
        dst_rect: [f32; 4],
        src: [f32; 4],
        tint: [f32; 4],
    ) {
        let Some(target) = self.textures.get(&texture_id(dst)) else {
            return;
        };
        let Some(texture) = self.textures.get(&sampled.base()) else {
            return;
        };
        let mut batch = QuadBatch::new();
        batch.push(
            sampled,
            Quad {
                dst: dst_rect,
                src,
                tint,
                texture_size: [texture.width as f32, texture.height as f32],
                rotation: 0.0,
                origin: [0.0; 2],
                tone: [0.0; 4],
                color: [0.0; 4],
                bush: susanoo_render::NO_BUSH,
            },
        );
        self.renderer.draw(
            &self.gpu,
            Draw {
                view: &target.view,
                format: susanoo_render::wgpu::TextureFormat::Rgba8Unorm,
                size: (target.width, target.height),
                textures: &self.textures,
                batch: &batch,
                clear: None,
                blend: BlendMode::Replace,
                block: "bitmap op",
                scissor: None,
            },
        );
    }

    /// `Bitmap#fill_rect`, `#clear_rect`, `#clear`: every pixel of `rect`
    /// becomes `rgba`.
    fn bitmap_fill(&mut self, dst: i32, rect: [i32; 4], rgba: [f32; 4]) {
        self.ops += 1;
        let [x, y, w, h] = rect.map(|v| v as f32);
        self.replace_into(
            dst,
            texture_id(WHITE),
            [x, y, w, h],
            [0.0, 0.0, 1.0, 1.0],
            rgba,
        );
    }

    /// The fast blit: `src_rect` of `src` replaces `dst_rect` of `dst`.
    fn bitmap_copy(
        &mut self,
        dst: i32,
        dst_rect: [f32; 4],
        src: i32,
        src_rect: [f32; 4],
        smooth: bool,
    ) {
        self.ops += 1;
        if self.large_source_tiles(src, dst_rect, src_rect, |s, tile, d, r| {
            s.bitmap_copy(dst, d, tile, r, smooth);
        }) {
            return;
        }
        let mut src_rect = src_rect;
        let id = self.readable_source(dst, src, &mut src_rect);
        let sampled = if smooth { id.smooth() } else { id };
        let [x, y, w, h] = src_rect;
        self.replace_into(dst, sampled, dst_rect, [x, y, x + w, y + h], [1.0; 4]);
        self.textures.remove(&SELF_BLIT);
        self.textures.remove(&CPU_SOURCE);
    }

    #[allow(clippy::too_many_arguments)]
    fn bitmap_blend_into(
        &mut self,
        dst: i32,
        dst_rect: [f32; 4],
        src: i32,
        src_rect: [f32; 4],
        opacity: f32,
        smooth: bool,
    ) {
        if self.large_source_tiles(src, dst_rect, src_rect, |s, tile, d, r| {
            s.bitmap_blend_into(dst, d, tile, r, opacity, smooth);
        }) {
            return;
        }
        let mut src_rect = src_rect;
        let source = self.readable_source(dst, src, &mut src_rect);
        if let (Some(target), Some(source)) = (
            self.textures.get(&texture_id(dst)),
            self.textures.get(&source),
        ) {
            self.bitmap_blend.draw(
                &self.gpu, target, dst_rect, source, src_rect, opacity, smooth,
            );
        }
        self.textures.remove(&SELF_BLIT);
        self.textures.remove(&CPU_SOURCE);
    }

    /// A sampled CPU rectangle may itself exceed the device limit. Draw it
    /// in source-space tiles with a one-pixel sampling border. Each interior
    /// maps to a disjoint part of the destination, even when scaled/mirrored.
    /// Small crops retain their single-quad arithmetic (the text goldens).
    fn large_source_tiles(
        &mut self,
        src: i32,
        dst: [f32; 4],
        rect: [f32; 4],
        mut draw: impl FnMut(&mut Self, i32, [f32; 4], [f32; 4]),
    ) -> bool {
        let Some(image) = self.cpu.get(&src) else {
            return false;
        };
        let [sx, sy, sw, sh] = rect;
        let x0 = sx.min(sx + sw).floor().max(0.0) as u32;
        let y0 = sy.min(sy + sh).floor().max(0.0) as u32;
        let x1 = sx.max(sx + sw).ceil().min(image.width as f32) as u32;
        let y1 = sy.max(sy + sh).ceil().min(image.height as f32) as u32;
        let limit = self.gpu.device.limits().max_texture_dimension_2d;
        if x1.saturating_sub(x0) <= limit && y1.saturating_sub(y0) <= limit {
            return false;
        }
        if sw == 0.0 || sh == 0.0 {
            return true;
        }
        let step = limit.saturating_sub(2).max(1);
        for y in (y0..y1).step_by(step as usize) {
            for x in (x0..x1).step_by(step as usize) {
                let end_x = x.saturating_add(step).min(x1);
                let end_y = y.saturating_add(step).min(y1);
                let tx = x.saturating_sub(1).max(x0);
                let ty = y.saturating_sub(1).max(y0);
                let ex = end_x.saturating_add(1).min(x1);
                let ey = end_y.saturating_add(1).min(y1);
                let image = &self.cpu[&src];
                let mut pixels = Vec::with_capacity(((ex - tx) * (ey - ty)) as usize * 4);
                for row in ty..ey {
                    let start = (row as usize * image.width as usize + tx as usize) * 4;
                    pixels.extend_from_slice(&image.pixels[start..start + (ex - tx) as usize * 4]);
                }
                let texture =
                    Texture::from_rgba(&self.gpu, ex - tx, ey - ty, &pixels, Filter::Nearest);
                self.textures.insert(CPU_SOURCE, texture);
                let left = (x as f32).max(sx.min(sx + sw));
                let top = (y as f32).max(sy.min(sy + sh));
                let right = (end_x as f32).min(sx.max(sx + sw));
                let bottom = (end_y as f32).min(sy.max(sy + sh));
                let d = [
                    dst[0] + (left - sx) * dst[2] / sw,
                    dst[1] + (top - sy) * dst[3] / sh,
                    (right - left) * dst[2] / sw,
                    (bottom - top) * dst[3] / sh,
                ];
                draw(
                    self,
                    CPU_SOURCE.0 as i32,
                    d,
                    [
                        left - tx as f32,
                        top - ty as f32,
                        right - left,
                        bottom - top,
                    ],
                );
                self.textures.remove(&CPU_SOURCE);
            }
        }
        true
    }

    /// The texture to sample when drawing `src` into `dst`: `src` itself, or
    /// for a bitmap blitted onto itself a copy of it ([`SELF_BLIT`], removed
    /// by the caller), since a texture cannot be sampled while drawn into.
    fn readable_source(&mut self, dst: i32, src: i32, rect: &mut [f32; 4]) -> TextureId {
        if let Some(image) = self.cpu.get(&src) {
            // Only the sampled rows go up: a tileset can exceed the device's
            // texture limit. Keep the source rectangle relative to that crop.
            let [x, y, w, h] = *rect;
            let x0 = x.min(x + w).floor().max(0.0) as u32;
            let y0 = y.min(y + h).floor().max(0.0) as u32;
            let x1 = x.max(x + w).ceil().min(image.width as f32) as u32;
            let y1 = y.max(y + h).ceil().min(image.height as f32) as u32;
            if x1 <= x0 || y1 <= y0 {
                return CPU_SOURCE;
            }
            let mut pixels = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize * 4);
            for row in y0..y1 {
                let start = (row as usize * image.width as usize + x0 as usize) * 4;
                pixels.extend_from_slice(&image.pixels[start..start + (x1 - x0) as usize * 4]);
            }
            let texture = Texture::from_rgba(&self.gpu, x1 - x0, y1 - y0, &pixels, Filter::Nearest);
            self.textures.insert(CPU_SOURCE, texture);
            rect[0] -= x0 as f32;
            rect[1] -= y0 as f32;
            return CPU_SOURCE;
        }
        if dst != src {
            return texture_id(src);
        }
        let Some(texture) = self.textures.get(&texture_id(src)) else {
            return texture_id(src);
        };
        let (w, h) = (texture.width, texture.height);
        let copy = Texture::empty(&self.gpu, w, h);
        let mut encoder = self.gpu.device.create_command_encoder(
            &susanoo_render::wgpu::CommandEncoderDescriptor {
                label: Some("self blit"),
            },
        );
        encoder.copy_texture_to_texture(
            texture.texture.as_image_copy(),
            copy.texture.as_image_copy(),
            susanoo_render::wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit([encoder.finish()]);
        self.textures.insert(SELF_BLIT, copy);
        SELF_BLIT
    }

    /// One step of a scene's atlas: creates it, then copies the tileset and
    /// the autotiles into it, unscaled.
    fn scene_atlas_op(&mut self, op: &susanoo_scene::tilemap::AtlasOp) {
        use susanoo_scene::tilemap::AtlasOp;
        self.ops += 1;
        match op {
            AtlasOp::Create { id, width, height } => {
                if *id <= 0 || *width <= 0 || *height <= 0 {
                    return;
                }
                let texture = Texture::empty(&self.gpu, *width as u32, *height as u32);
                self.textures.insert(texture_id(*id), texture);
            }
            AtlasOp::Copy {
                dst,
                pos,
                src,
                rect,
            } => {
                let [x, y, w, h] = rect.map(|v| v as f32);
                self.copy_rect(*dst, *pos, texture_id(*src), [x, y, w, h]);
            }
            AtlasOp::CopyPixels {
                dst,
                pos,
                pixels,
                rect,
            } => {
                // The scratch holds `rect` already cropped out of the rows,
                // so it is copied from its own corner.
                let Some(scratch) = self.upload_rect(*pixels, *rect) else {
                    return;
                };
                let [_, _, w, h] = rect.map(|v| v as f32);
                self.copy_rect(*dst, *pos, scratch, [0.0, 0.0, w, h]);
                self.textures.remove(&ATLAS_SCRATCH);
            }
            AtlasOp::Upload {
                id,
                pos,
                width,
                height,
                pixels,
            } => {
                self.upload_at(*id, *pos, *width, *height, pixels);
            }
        }
    }

    /// Writes generated RGBA rows (a whole image) into `dst` at `pos`.
    fn upload_at(&mut self, dst: i32, pos: [i32; 2], width: i32, height: i32, rgba: &[u8]) {
        if width <= 0 || height <= 0 || rgba.len() != width as usize * height as usize * 4 {
            crate::host::log("render: a scene uploaded the wrong number of pixels");
            return;
        }
        let Some(target) = self.textures.get(&texture_id(dst)) else {
            return;
        };
        let (x, y) = (pos[0].max(0) as u32, pos[1].max(0) as u32);
        if x + width as u32 > target.width || y + height as u32 > target.height {
            crate::host::log("render: a scene uploaded past its texture");
            return;
        }
        self.gpu.queue.write_texture(
            susanoo_render::wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: susanoo_render::wgpu::Origin3d { x, y, z: 0 },
                aspect: susanoo_render::wgpu::TextureAspect::All,
            },
            rgba,
            susanoo_render::wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width as u32 * 4),
                rows_per_image: Some(height as u32),
            },
            susanoo_render::wgpu::Extent3d {
                width: width as u32,
                height: height as u32,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Copies `src_rect` of `sampled` into `dst` at `pos`, unscaled and
    /// untinted (the atlas is assembled from disjoint rectangles).
    fn copy_rect(&mut self, dst: i32, pos: [i32; 2], sampled: TextureId, src_rect: [f32; 4]) {
        let [x, y, w, h] = src_rect;
        let dst_rect = [pos[0] as f32, pos[1] as f32, w, h];
        self.replace_into(dst, sampled, dst_rect, [x, y, x + w, y + h], [1.0; 4]);
    }

    /// Puts `rect` of a bitmap's RGBA rows into the scratch texture.
    fn upload_rect(
        &mut self,
        pixels: susanoo_scene::tilemap::Pixels,
        rect: [i32; 4],
    ) -> Option<TextureId> {
        let [x, y, width, height] = rect;
        let (pitch, source_w, source_h) = (pixels.pitch, pixels.width, pixels.height);
        if pixels.data.is_null()
            || width <= 0
            || height <= 0
            || pitch < source_w * 4
            || x < 0
            || y < 0
            || x + width > source_w
            || y + height > source_h
        {
            return None;
        }
        let pitch = pitch as usize;
        let row_bytes = width as usize * 4;
        // SAFETY: the engine owns source_h rows of pitch bytes
        // (the host frame's `tileset_pixels`).
        let rows = unsafe { std::slice::from_raw_parts(pixels.data, pitch * source_h as usize) };
        let mut rgba = Vec::with_capacity(row_bytes * height as usize);
        for row in rows
            .chunks_exact(pitch)
            .skip(y as usize)
            .take(height as usize)
        {
            let start = x as usize * 4;
            rgba.extend_from_slice(&row[start..start + row_bytes]);
        }
        let texture = Texture::from_rgba(
            &self.gpu,
            width as u32,
            height as u32,
            &rgba,
            Filter::Nearest,
        );
        self.textures.insert(ATLAS_SCRATCH, texture);
        Some(ATLAS_SCRATCH)
    }

    /// `Bitmap#gradient_fill_rect`: a two-texel texture sampled linearly from
    /// the first texel's centre to the second's, which interpolates at pixel
    /// centres exactly as the engine's own gradient did.
    fn bitmap_gradient(
        &mut self,
        dst: i32,
        rect: [i32; 4],
        c1: [f32; 4],
        c2: [f32; 4],
        vertical: bool,
    ) {
        self.ops += 1;
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut pixels = c1.map(byte).to_vec();
        pixels.extend(c2.map(byte));
        let (w, h, src) = if vertical {
            (1, 2, [0.0, 0.5, 1.0, 1.5])
        } else {
            (2, 1, [0.5, 0.0, 1.5, 1.0])
        };
        // A scratch id the engine never hands out (its ids count up from 1).
        let id = TextureId((u32::MAX >> 1) - 1);
        self.textures.insert(
            id,
            Texture::from_rgba(&self.gpu, w, h, &pixels, Filter::Linear),
        );
        let [x, y, rw, rh] = rect.map(|v| v as f32);
        self.replace_into(dst, id, [x, y, rw, rh], src, [1.0; 4]);
        self.textures.remove(&id);
    }

    /// `Bitmap#radial_blur`, as the engine draws it: the bitmap and four
    /// mirrored neighbours (so turned corners sample a reflection, not
    /// transparency) drawn `divisions` times, turned evenly over `angle`
    /// degrees around the centre, added onto transparency at
    /// `1 / divisions` opacity each, sampled linearly.
    fn bitmap_radial_blur(&mut self, dst: i32, angle: i32, divisions: i32) {
        self.ops += 1;
        let Some(target) = self.textures.get(&texture_id(dst)) else {
            return;
        };
        let (w, h) = (target.width, target.height);
        let angle = angle.clamp(0, 359) as f32;
        let divisions = divisions.clamp(2, 100);
        // The source: a copy, since the bitmap itself is the target.
        let scratch = TextureId((u32::MAX >> 1) - 2);
        self.textures
            .insert(scratch, Texture::empty(&self.gpu, w, h));
        let (fw, fh) = (w as f32, h as f32);
        self.replace_into(
            scratch.0 as i32,
            texture_id(dst),
            [0.0, 0.0, fw, fh],
            [0.0, 0.0, fw, fh],
            [1.0; 4],
        );
        // Centre, upper, lower, left, right (Quad::setTexPosRect in the
        // engine: a negative extent mirrors).
        let rects = [
            [0.0, 0.0, fw, fh],
            [0.0, 0.0, fw, -fh],
            [0.0, fh * 2.0, fw, -fh],
            [0.0, 0.0, -fw, fh],
            [fw * 2.0, 0.0, -fw, fh],
        ];
        let step = angle / (divisions - 1) as f32;
        let base = -angle / 2.0;
        let opacity = 1.0 / divisions as f32;
        let centre = [fw / 2.0, fh / 2.0];
        let mut batch = QuadBatch::new();
        for i in 0..divisions {
            // The engine's Transform turns by degrees the sprite way round.
            let rotation = -(base + i as f32 * step).to_radians();
            for dst_rect in rects {
                batch.push(
                    scratch.smooth(),
                    Quad {
                        dst: dst_rect,
                        src: [0.0, 0.0, fw, fh],
                        tint: [1.0, 1.0, 1.0, opacity],
                        texture_size: [fw, fh],
                        rotation,
                        origin: [centre[0] - dst_rect[0], centre[1] - dst_rect[1]],
                        tone: [0.0; 4],
                        color: [0.0; 4],
                        bush: susanoo_render::NO_BUSH,
                    },
                );
            }
        }
        let Some(target) = self.textures.get(&texture_id(dst)) else {
            return;
        };
        self.renderer.draw(
            &self.gpu,
            Draw {
                view: &target.view,
                format: susanoo_render::wgpu::TextureFormat::Rgba8Unorm,
                size: (w, h),
                textures: &self.textures,
                batch: &batch,
                clear: Some([0.0; 4]),
                blend: BlendMode::Addition,
                block: "radial blur",
                scissor: None,
            },
        );
        self.textures.remove(&scratch);
    }

    /// Drops the swapchain and the reference to the window it was made from.
    /// The surface drops first (declaration order), and every call site holds
    /// the state lock, so no present can be inside the surface this releases.
    #[cfg(target_os = "android")]
    fn drop_surface(&mut self) {
        self.surface = None;
        self.surface_failed = None;
        self.surface_key = None;
        // The picture on the old target went with it.
        self.shown = None;
        // Explicitly after the swapchain: a wgpu surface must never outlive the
        // `ANativeWindow` it presents into.
        self.native = None;
    }

    /// Makes the swapchain for `target` and keeps what it was made from alive
    /// for as long as it exists.
    #[cfg(target_os = "android")]
    fn make_surface(
        &mut self,
        target: &crate::main_surface::Target,
        width: u32,
        height: u32,
    ) -> bool {
        // The presenter's own reference keeps the window alive for the
        // swapchain's whole life, whatever `main_surface` does next.
        self.native = Some(std::sync::Arc::clone(&target.window));
        // SAFETY: `self.native` now holds the reference.
        let window = unsafe { crate::main_surface::android_window(target) };
        match susanoo_render::WindowSurface::for_android_window(&self.gpu, window, width, height) {
            Ok(surface) => {
                crate::host::log(&format!(
                    "render: native surface {width}x{height} as {:?}",
                    surface.format()
                ));
                self.surface = Some(surface);
                self.surface_key = Some(SurfaceKey(target.generation));
                true
            }
            Err(err) => {
                crate::host::log(&format!("render: no surface for the picture: {err}"));
                self.surface = None;
                self.surface_key = None;
                self.native = None;
                false
            }
        }
    }

    /// Shows the last frame drawn on the target — Android's native game
    /// surface — fitted with its aspect kept and centred, black around it.
    /// Answers whether a picture was presented: a game's picture before the
    /// engine composed one is nothing at all, and a desktop run has no surface.
    #[cfg(target_os = "android")]
    fn present_picture(&mut self, with_game: bool) -> bool {
        let Some(target) = present_source() else {
            return false;
        };
        let (width, height) = target.size;
        if width == 0 || height == 0 {
            return false;
        }
        // A new native surface: the old swapchain belongs to a target that is
        // gone.
        let key = SurfaceKey(target.generation);
        if self.surface_key != Some(key) {
            self.drop_surface();
        }
        if self.surface.is_none() {
            if self.surface_failed == Some(key) {
                // The driver refused this exact target: a swapchain is made
                // again only when the target changes.
                return false;
            }
            if !self.make_surface(&target, width, height) {
                self.surface_failed = Some(key);
                return false;
            }
            self.surface_failed = None;
        }
        let Some(surface) = self.surface.as_mut() else {
            return false;
        };
        if surface.size() != (width, height) {
            surface.resize(&self.gpu, width, height);
        }
        // A game's picture is the frame the engine composed; before it composed
        // one there is nothing of the engine's to show, and taking a swapchain
        // image only to drop it discards that image (wgpu 30 discards what is
        // not presented).
        if with_game && self.target.is_none() {
            return false;
        }
        let format = surface.format();
        let Some(frame) = surface.acquire(&self.gpu) else {
            return false;
        };
        let view = susanoo_render::WindowSurface::frame_view(&frame);

        if !with_game || !self.paint_game_picture(&view, format, (width, height)) {
            return false;
        }
        self.gpu.queue.present(frame);
        self.shown = Some(SurfaceShown {
            generation: target.generation,
            size: (width, height),
        });
        true
    }

    /// The desktop has no native game surface: nothing is presented.
    #[cfg(not(target_os = "android"))]
    fn present_picture(&mut self, _with_game: bool) -> bool {
        false
    }

    /// Paints the engine's last composed frame into `view`, with the optional
    /// ambilight backdrop behind it. Answers whether there was a picture; this
    /// is separated from [`Shadow::present_picture`] so the composition can be
    /// checked offscreen, without a window or a swapchain.
    fn paint_game_picture(
        &mut self,
        view: &susanoo_render::wgpu::TextureView,
        format: susanoo_render::wgpu::TextureFormat,
        size: (u32, u32),
    ) -> bool {
        let (width, height) = size;
        // The frame as a texture to sample.
        let screen = TextureId((u32::MAX >> 1) - 2);
        self.copy_screen_into(screen);
        let Some(picture) = self.textures.get(&screen) else {
            return false;
        };
        let layout = Letterbox::fit([picture.width, picture.height], [width, height]);
        let (pw, ph) = (picture.width as f32, picture.height as f32);
        // The backdrop is one extra pass, and only when it has somewhere to
        // show: the feature is on and the window really has bars. With the
        // feature off (the default) or a window that exactly fits the picture,
        // this present is the same one the renderer always made.
        let backdrop = ambilight() && layout.has_bars();
        if backdrop {
            self.renderer.draw_backdrop(
                &self.gpu,
                Backdrop {
                    view,
                    format,
                    size,
                    textures: &self.textures,
                    picture: screen,
                    layout,
                    clear: [0.0, 0.0, 0.0, 1.0],
                    block: "present backdrop",
                },
            );
        }
        let mut batch = QuadBatch::new();
        batch.push(
            screen.smooth(),
            Quad {
                dst: layout.dst,
                src: [0.0, 0.0, pw, ph],
                tint: [1.0; 4],
                texture_size: [pw, ph],
                rotation: 0.0,
                origin: [0.0; 2],
                tone: [0.0; 4],
                color: [0.0; 4],
                bush: susanoo_render::NO_BUSH,
            },
        );
        self.renderer.draw(
            &self.gpu,
            Draw {
                view,
                format,
                size,
                textures: &self.textures,
                batch: &batch,
                // The backdrop pass already cleared the window; clearing
                // again here would erase it.
                clear: (!backdrop).then_some([0.0, 0.0, 0.0, 1.0]),
                blend: BlendMode::Replace,
                block: "present",
                scissor: None,
            },
        );
        true
    }

    /// Copies the frame drawn so far into the [`SNAPSHOT`] texture.
    fn take_snapshot(&mut self) {
        self.copy_screen_into(texture_id(SNAPSHOT));
    }

    /// Copies the screen as drawn so far into texture `id`, (re)creating it
    /// at the screen's size.
    fn copy_screen_into(&mut self, id: TextureId) {
        let Some(target) = self.target.as_ref() else {
            return;
        };
        let (width, height) = (target.width, target.height);
        if self
            .textures
            .get(&id)
            .is_none_or(|t| (t.width, t.height) != (width, height))
        {
            let blank = vec![0; width as usize * height as usize * 4];
            self.textures.insert(
                id,
                Texture::from_rgba(&self.gpu, width, height, &blank, Filter::Nearest),
            );
        }
        let Some(copy) = self.textures.get(&id) else {
            return;
        };
        let mut encoder = self.gpu.device.create_command_encoder(
            &susanoo_render::wgpu::CommandEncoderDescriptor {
                label: Some("engine snapshot"),
            },
        );
        encoder.copy_texture_to_texture(
            target.texture.as_image_copy(),
            copy.texture.as_image_copy(),
            susanoo_render::wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit(Some(encoder.finish()));
    }

    /// Clears texture `id` to transparent, as the engine clears a target
    /// before drawing into it.
    fn clear_texture(&mut self, id: TextureId) {
        let Some(texture) = self.textures.get(&id) else {
            return;
        };
        let empty = QuadBatch::new();
        self.renderer.draw(
            &self.gpu,
            Draw {
                view: &texture.view,
                format: susanoo_render::wgpu::TextureFormat::Rgba8Unorm,
                size: (texture.width, texture.height),
                textures: &self.textures,
                batch: &empty,
                clear: Some([0.0; 4]),
                blend: BlendMode::Normal,
                block: "engine target clear",
                scissor: None,
            },
        );
    }

    fn draw_frame(&mut self) {
        let (width, height) = self.size;
        if width == 0 || height == 0 {
            return;
        }
        let format = susanoo_render::wgpu::TextureFormat::Rgba8Unorm;
        if self
            .target
            .as_ref()
            .is_none_or(|t| (t.width, t.height) != (width, height))
        {
            self.target = Some(Target::new(&self.gpu, width, height, format));
        }
        let Some(target) = self.target.as_ref() else {
            return;
        };

        // The screen starts opaque black, as the engine clears it.
        let empty = QuadBatch::new();
        self.renderer.draw(
            &self.gpu,
            Draw {
                view: &target.view,
                format,
                size: (width, height),
                textures: &self.textures,
                batch: &empty,
                clear: Some([0.0, 0.0, 0.0, 1.0]),
                blend: BlendMode::Normal,
                block: "engine clear",
                scissor: None,
            },
        );

        // Where quads go: the screen, or an offscreen texture by id.
        let mut destination: Option<TextureId> = None;
        for run in passes(&self.frame) {
            if run.is_empty() {
                match self.frame[run.start] {
                    Item::Snapshot if destination.is_none() => self.take_snapshot(),
                    Item::Snapshot => {}
                    Item::Target(None) => destination = None,
                    Item::Target(Some((id, w, h))) => {
                        let id = texture_id(id);
                        if self
                            .textures
                            .get(&id)
                            .is_none_or(|t| (t.width, t.height) != (w, h))
                        {
                            self.textures.insert(id, Texture::empty(&self.gpu, w, h));
                        }
                        destination = Some(id);
                        self.clear_texture(id);
                    }
                    Item::Transition {
                        frozen,
                        current,
                        map,
                        prog,
                        vague,
                    } => {
                        let (Some(target), Some(frozen), Some(current)) = (
                            self.target.as_ref(),
                            self.textures.get(&texture_id(frozen)),
                            self.textures.get(&texture_id(current)),
                        ) else {
                            continue;
                        };
                        let map = (map > 0)
                            .then(|| self.textures.get(&texture_id(map)))
                            .flatten();
                        self.transition.draw(
                            &self.gpu,
                            &target.view,
                            format,
                            (width, height),
                            frozen,
                            current,
                            map,
                            prog,
                            vague,
                        );
                    }
                    Item::Quad(_) => {}
                }
                continue;
            }
            let (view, size) = match destination {
                None => match self.target.as_ref() {
                    Some(target) => (&target.view, (width, height)),
                    None => return,
                },
                Some(id) => match self.textures.get(&id) {
                    Some(texture) => (&texture.view, (texture.width, texture.height)),
                    None => continue,
                },
            };
            let mut batch = QuadBatch::new();
            let mut first = None;
            for item in &self.frame[run.clone()] {
                let Item::Quad(quad) = item else {
                    continue;
                };
                first.get_or_insert(*quad);
                let id = texture_id(quad.texture);
                // A texture never samples itself while being drawn into.
                if Some(id) == destination {
                    continue;
                }
                let Some(texture) = self.textures.get(&id) else {
                    continue;
                };
                let sampled = if (quad.bush[3] as u32) & FLAG_SMOOTH != 0 {
                    id.smooth()
                } else {
                    id
                };
                batch.push(
                    sampled,
                    Quad {
                        dst: quad.dst,
                        src: quad.src,
                        tint: quad.tint,
                        texture_size: [texture.width as f32, texture.height as f32],
                        rotation: quad.rotation,
                        origin: quad.origin,
                        tone: quad.tone,
                        color: quad.color,
                        bush: quad.bush,
                    },
                );
            }
            let Some(first) = first else {
                continue;
            };
            self.renderer.draw(
                &self.gpu,
                Draw {
                    view,
                    format,
                    size,
                    textures: &self.textures,
                    batch: &batch,
                    clear: None,
                    blend: blend_mode(first.blend),
                    block: "engine",
                    scissor: scissor(first.clip, size),
                },
            );
        }
    }
}

/* ---- the frame sequencer's side ---------------------------------------- */

static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the host installed [`HOST_RENDER`] with the engine. The frame
/// sequencer (`frame_host.rs`) draws only then, as the engine's
/// `SusanooHost::render()` answered NULL when the table was never set
/// (`SUSANOO_RENDER=off`, or an engine without the host renderer).
pub(crate) fn installed() -> bool {
    INSTALLED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Marks the table installed (`engine::install_tables`, after
/// `mkxpz_set_host_render` accepted it).
pub(crate) fn install() {
    INSTALLED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The scene's drawing as the frame sequencer calls it: the table's entries
/// with the host's null user pointer, which is the only context a frame has.
/// The engine's own `HostRender` (`display/host-render.cpp` folded into
/// `graphics.cpp`, now gone) forwarded exactly these, so this is the same
/// frame, one Rust call shorter.
pub(crate) mod scene {
    use susanoo_scene::quad::RenderQuad;

    /// Opens a frame of `width` x `height`.
    pub(crate) fn begin(width: i32, height: i32) {
        // SAFETY: the entry ignores its user pointer.
        unsafe { super::begin_frame(std::ptr::null_mut(), width, height) }
    }

    /// Hands the frame to the renderer.
    pub(crate) fn end() {
        // SAFETY: as above.
        unsafe { super::end_frame(std::ptr::null_mut()) }
    }

    /// Queues a quad, its clip narrowed to the scene's.
    pub(crate) fn quad(quad: &RenderQuad) {
        // SAFETY: as above; `quad` is a live quad for the call.
        unsafe { super::draw_quad(std::ptr::null_mut(), quad) }
    }

    /// Pushes the clip a viewport's children are drawn inside.
    pub(crate) fn push_clip(clip: [i32; 4]) {
        // SAFETY: as above.
        unsafe { super::push_clip(std::ptr::null_mut(), clip[0], clip[1], clip[2], clip[3]) }
    }

    /// Pops the innermost clip.
    pub(crate) fn pop_clip() {
        // SAFETY: as above.
        unsafe { super::pop_clip(std::ptr::null_mut()) }
    }

    /// Following quads go into `id` (cleared first).
    pub(crate) fn begin_target(id: i32, width: i32, height: i32) {
        // SAFETY: as above.
        unsafe { super::begin_target(std::ptr::null_mut(), id, width, height) }
    }

    /// Back to the screen.
    pub(crate) fn end_target() {
        // SAFETY: as above.
        unsafe { super::end_target(std::ptr::null_mut()) }
    }

    /// Copies the frame drawn so far into `quad::SNAPSHOT`.
    pub(crate) fn snapshot() {
        // SAFETY: as above.
        unsafe { super::snapshot(std::ptr::null_mut()) }
    }

    /// Keeps the frame the renderer just finished as `id`.
    pub(crate) fn keep(id: i32) {
        // SAFETY: as above.
        unsafe { super::keep_frame(std::ptr::null_mut(), id) }
    }

    /// One transition frame (`Graphics.transition`).
    pub(crate) fn transition(frozen: i32, current: i32, map: i32, prog: f32, vague: f32) {
        // SAFETY: as above.
        unsafe { super::transition(std::ptr::null_mut(), frozen, current, map, prog, vague) }
    }
}

/// The window's vertical sync, as the engine asks for it before a swap. This
/// host's present mode is `Fifo`, so nothing changes; the answer is the
/// table's, kept because the engine reads it.
pub(crate) fn swap_interval(interval: i32) -> i32 {
    // SAFETY: the entry ignores its user pointer.
    unsafe { set_swap_interval(std::ptr::null_mut(), interval) }
}

#[cfg(feature = "wasm-host")]
#[path = "wasm_host/render_state.rs"]
pub(crate) mod wasm_state;

#[cfg(test)]
#[path = "render_gpu_tests.rs"]
mod gpu_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(blend: i32, clip: [i32; 4]) -> RenderQuad {
        RenderQuad {
            dst: [0.0; 4],
            src: [0.0; 4],
            tint: [1.0; 4],
            rotation: 0.0,
            origin: [0.0; 2],
            tone: [0.0; 4],
            color: [0.0; 4],
            bush: [0.0, 0.0, 1.0, 0.0],
            clip,
            texture: 1,
            blend,
            effects: 0,
        }
    }

    #[test]
    fn the_quad_matches_the_c_layout() {
        // 4 + 4 + 4 floats, 1 + 2 floats, 3 * 4 effect floats, 4 ints, and
        // texture, blend, effects.
        assert_eq!(std::mem::size_of::<RenderQuad>(), (12 + 3 + 12 + 4 + 3) * 4);
    }

    #[test]
    fn passes_follow_blend_and_clip_in_paint_order() {
        let none = [0, 0, -1, -1];
        let view = [10, 10, 50, 50];
        let frame = [
            Item::Quad(quad(1, none)),
            Item::Quad(quad(1, none)),
            Item::Quad(quad(2, none)),
            Item::Quad(quad(1, view)),
            Item::Quad(quad(1, view)),
            Item::Quad(quad(1, none)),
        ];
        assert_eq!(passes(&frame), vec![0..2, 2..3, 3..5, 5..6]);
        assert!(passes(&[]).is_empty());
    }

    #[test]
    fn a_snapshot_splits_the_passes_where_it_was_asked_for() {
        let none = [0, 0, -1, -1];
        let frame = [
            Item::Quad(quad(1, none)),
            Item::Snapshot,
            Item::Quad(quad(1, none)),
            Item::Snapshot,
            Item::Snapshot,
        ];
        assert_eq!(passes(&frame), vec![0..1, 1..1, 2..3, 3..3, 4..4]);
    }

    #[test]
    fn the_host_textures_have_ids_of_their_own() {
        assert_eq!(texture_id(WHITE), TextureId(0));
        assert_eq!(texture_id(SNAPSHOT), TextureId(u32::MAX >> 1));
        assert!(!texture_id(SNAPSHOT).is_smooth());
        assert_eq!(texture_id(7), TextureId(7));
    }

    #[test]
    fn a_quad_is_narrowed_by_the_scene_clip() {
        // A quad without a clip of its own takes the scene's.
        assert_eq!(
            narrow_clip([0, 0, 0, 0], Some([10, 10, 50, 50])),
            [10, 10, 50, 50]
        );
        // Two clips intersect.
        assert_eq!(
            narrow_clip([20, 20, 100, 100], Some([10, 10, 50, 50])),
            [20, 20, 40, 40]
        );
        // A clip wholly outside the scene's is empty, not negative.
        assert_eq!(
            narrow_clip([200, 200, 10, 10], Some([10, 10, 50, 50])),
            [200, 200, 0, 0]
        );
        // With no scene clip, a quad's own clip stays and a missing one means
        // "none" (-1 height).
        assert_eq!(narrow_clip([1, 2, 3, 4], None), [1, 2, 3, 4]);
        assert_eq!(narrow_clip([0, 0, 0, 0], None), [0, 0, -1, -1]);
    }

    #[test]
    fn a_clip_is_kept_inside_the_target() {
        assert_eq!(scissor([0, 0, -1, -1], (640, 480)), None);
        assert_eq!(
            scissor([10, 20, 30, 40], (640, 480)),
            Some([10, 20, 30, 40])
        );
        assert_eq!(scissor([-10, -5, 30, 40], (640, 480)), Some([0, 0, 20, 35]));
        assert_eq!(
            scissor([600, 470, 100, 100], (640, 480)),
            Some([600, 470, 40, 10])
        );
        assert_eq!(scissor([700, 0, 10, 10], (640, 480)), Some([640, 0, 0, 10]));
    }

    #[test]
    fn blend_modes_follow_the_header() {
        assert_eq!(blend_mode(0), BlendMode::KeepDestAlpha);
        assert_eq!(blend_mode(1), BlendMode::Normal);
        assert_eq!(blend_mode(2), BlendMode::Addition);
        assert_eq!(blend_mode(3), BlendMode::Substraction);
    }

    #[test]
    fn a_repaint_is_due_only_for_a_target_that_lost_the_picture() {
        let shown = SurfaceShown {
            generation: 3,
            size: (1080, 2404),
        };
        assert!(
            !repaint_due(Some(shown), shown, true),
            "the target that showed the picture carries it"
        );
        assert!(
            !repaint_due(Some(shown), shown, false),
            "nothing was composed to show"
        );
        assert!(
            repaint_due(None, shown, true),
            "a surface that never showed it"
        );
        let rotated = SurfaceShown {
            generation: 3,
            size: (2404, 1080),
        };
        assert!(
            repaint_due(Some(shown), rotated, true),
            "a resize on the same generation"
        );
        let recreated = SurfaceShown {
            generation: 4,
            size: (1080, 2404),
        };
        assert!(
            repaint_due(Some(shown), recreated, true),
            "a new surface with the old size"
        );
    }

    #[test]
    fn a_guest_without_a_surface_presents_nothing_and_reads_nothing_back() {
        // There is no attached platform surface in a unit test (and off Android
        // none exists at all): the guest's present and the repaint answer
        // false, and no picture is pulled out of the renderer on the way.
        assert!(!present_guest_frame());
        assert!(!repaint_guest_frame());
        assert!(!surface_renewed());
    }
}
