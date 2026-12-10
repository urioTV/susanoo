//! The game's present target: the native surface the host hands over.
//!
//! The host application owns a `SurfaceView` and hands its Java `Surface` to
//! the engine, which native code only sees as an `ANativeWindow`. This module
//! is that target's one owner: it acquires the window's reference, has the
//! renderer prove a backend can present on it (Vulkan first, OpenGL ES when
//! Vulkan cannot give a device or a presentable surface), and follows the
//! platform's surface lifecycle (created, changed, destroyed).
//!
//! Nothing here decides *when* the engine runs: a later JNI worker calls this
//! module. The contract it must keep:
//!
//! 1. `attach_from_surface` (or `attach_native_window`) before the engine
//!    thread starts; the engine is only started when it returns `true`. A
//!    `false` leaves the surface free to be tried again under the same
//!    generation.
//! 2. `resize` on `surfaceChanged` / a rotation.
//! 3. `detach` on `surfaceDestroyed` (its generation), then a new `attach`
//!    with a newer one. Generations must strictly increase.
//!
//! A call about an older generation is stale and changes nothing: the platform
//! has already reported a newer surface (or this one went away), and letting an
//! old one through would present into a window that is gone.
//!
//! The surface size reported here is the size the game's picture is fitted
//! into (`render::present_picture`) and the drawable size the engine reads for
//! its layout and mouse mapping (`render::window_size`). The presenter keeps
//! its own reference to the `ANativeWindow` for as long as a swapchain made
//! from it exists, so `detach` never leaves a swapchain behind a collected
//! window.
//!
//! # Blocking
//!
//! The **first** `attach` in a process blocks the calling thread while the
//! renderer opens a device for the surface: one adapter enumeration and one
//! device creation, on a probe thread this module spawns and joins. That is
//! typically tens to a few hundred milliseconds, and can be seconds on a slow
//! or cold driver; it never happens while the Kotlin UI thread is drawing if
//! the JNI worker calls this from a background thread. The call needs the
//! caller's JNI frame (`env` and the local `surface` reference are only valid
//! on the thread that made them), not Android's main thread, so a Kotlin
//! worker or coroutine may make it.
//!
//! Every later `attach` (a rotation, a second `surfaceCreated`) is cheap: when
//! a device is already open it is reused, no adapter is enumerated and no
//! second device is created. `resize`, `detach`, `size` and `generation` never
//! block on the GPU; `detach` waits only for the renderer's state lock, that
//! is, for a present already in flight to finish.
//!
//! A `surfaceChanged` that overtakes the attach on another thread is not lost:
//! a `resize` for the generation still being attached is remembered and becomes
//! the size that generation is installed with.
//!
//! The probe result is what `attach` returns: `true` only when a backend
//! accepted the surface, so the JNI worker must not start the engine before
//! that answer.

#[cfg(any(target_os = "android", test))]
use std::sync::Arc;
#[cfg(target_os = "android")]
use std::sync::Mutex;

/// A generation that means "nothing is attached".
pub const NO_GENERATION: u64 = 0;

/* ---- the lifecycle, independent of the platform ------------------------ */

/// One attachment: which platform surface, at which size.
#[cfg(any(target_os = "android", test))]
struct Attached<H> {
    generation: u64,
    width: u32,
    height: u32,
    /// The owned platform window. Shared with the presenter, which keeps it
    /// alive for as long as its swapchain was made from it.
    window: Arc<H>,
}

/// The attach/resize/detach rules, kept free of JNI and of the GPU so they are
/// testable on the desktop.
#[cfg(any(target_os = "android", test))]
struct Slots<H> {
    /// The newest generation that was completed or taken down: a stale
    /// `attach` or an old `detach` after a new surface arrived must not
    /// resurrect it.
    last: u64,
    /// The generation whose `attach` is being probed: a `detach` for it while
    /// the device opens cancels that attach, so a surface the platform already
    /// destroyed is never installed.
    pending: Option<u64>,
    /// A size the platform reported for `pending` while the device was still
    /// opening (`surfaceChanged` overtaking an `attach` on another thread): the
    /// attach installs this size, not the one it started with.
    pending_size: Option<(u32, u32)>,
    attached: Option<Attached<H>>,
}

/// What a completed `attach` did.
#[cfg(any(target_os = "android", test))]
enum Installed<H> {
    /// It is the current attachment. `previous`, if any, is the handle the
    /// caller must drop outside its lock (the presenter may still hold it).
    Now { previous: Option<Arc<H>> },
    /// The generation was superseded or detached while the probe ran: the
    /// handle is the caller's to release.
    Stale(Arc<H>),
}

#[cfg(any(target_os = "android", test))]
impl<H> Slots<H> {
    const fn new() -> Self {
        Self {
            last: NO_GENERATION,
            pending: None,
            pending_size: None,
            attached: None,
        }
    }

    /// Claims a generation before the device is opened. A generation that is
    /// not newer than the last completed (or taken down) one is stale.
    fn begin(&mut self, generation: u64) -> bool {
        if generation <= self.last {
            return false;
        }
        self.pending = Some(generation);
        self.pending_size = None;
        true
    }

    /// Installs the window of a generation claimed by [`Slots::begin`]. A
    /// generation a `detach` cancelled meanwhile is stale.
    fn commit(&mut self, generation: u64, width: u32, height: u32, window: Arc<H>) -> Installed<H> {
        if self.pending != Some(generation) {
            return Installed::Stale(window);
        }
        let (width, height) = self.pending_size.take().unwrap_or((width, height));
        self.pending = None;
        self.last = generation;
        let previous = self.attached.replace(Attached {
            generation,
            width,
            height,
            window,
        });
        Installed::Now {
            previous: previous.map(|attached| attached.window),
        }
    }

    /// Gives a claimed generation up: the attach failed (no backend, no
    /// presentable surface, or the render mode is off), so the same surface may
    /// be tried again under the same generation.
    fn give_up(&mut self, generation: u64) {
        if self.pending == Some(generation) {
            self.pending = None;
            self.pending_size = None;
        }
    }

    /// Follows a size change of the attached surface. A zero size is a surface
    /// that is not laid out yet and is ignored, as `WindowSurface::resize`
    /// ignores a minimised window.
    fn resize(&mut self, generation: u64, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        // A `surfaceChanged` that overtook the attach on another thread: the
        // size is kept for the commit.
        if self.pending == Some(generation) {
            self.pending_size = Some((width, height));
            return true;
        }
        let Some(attached) = self.attached.as_mut() else {
            return false;
        };
        if attached.generation != generation {
            return false;
        }
        if (attached.width, attached.height) == (width, height) {
            return true;
        }
        attached.width = width;
        attached.height = height;
        true
    }

    /// Takes the attachment down (or cancels the attach in flight), if
    /// `generation` is the one attached. The generation is remembered, so it
    /// can never come back.
    fn detach(&mut self, generation: u64) -> Option<Arc<H>> {
        if self.pending == Some(generation) {
            self.pending = None;
            self.pending_size = None;
        }
        let attached = match self.attached.as_ref() {
            Some(attached) if attached.generation == generation => self.attached.take(),
            _ => None,
        };
        // A detach names a generation that existed, so it can never be
        // installed later, even if this module never got as far as attaching
        // it.
        self.last = self.last.max(generation);
        attached.map(|attached| attached.window)
    }

    /// The current attachment, as a snapshot the caller may hold while
    /// presenting (the handle is shared, so it cannot be collected under it).
    fn current(&self) -> Option<(u64, (u32, u32), Arc<H>)> {
        self.attached.as_ref().map(|attached| {
            (
                attached.generation,
                (attached.width, attached.height),
                Arc::clone(&attached.window),
            )
        })
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.attached
            .as_ref()
            .map(|attached| (attached.width, attached.height))
    }

    fn generation(&self) -> u64 {
        self.attached
            .as_ref()
            .map_or(NO_GENERATION, |attached| attached.generation)
    }
}

/* ---- the Android window ------------------------------------------------ */

/// An `ANativeWindow` acquired from a Java `Surface`, owned by Rust.
///
/// `ANativeWindow_fromSurface` takes a reference; releasing it is what lets the
/// platform collect the surface. Everything made from the window must be gone
/// before the last reference is dropped, so it is shared: the presenter keeps
/// one for as long as its swapchain exists.
#[cfg(target_os = "android")]
pub(crate) struct NativeWindow {
    window: std::ptr::NonNull<std::ffi::c_void>,
}

/// SAFETY: an `ANativeWindow` is an opaque platform object with its own
/// reference count (Android API 26 and later document it as shared between
/// threads); the reference is owned here and released exactly once.
#[cfg(target_os = "android")]
unsafe impl Send for NativeWindow {}

/// SAFETY: as above; the reference is only read to hand out the pointer, and
/// every user keeps this object alive while it does.
#[cfg(target_os = "android")]
unsafe impl Sync for NativeWindow {}

#[cfg(target_os = "android")]
impl NativeWindow {
    /// The window behind a Java `Surface`.
    ///
    /// # Safety
    /// `env` must be the current thread's `JNIEnv` from a live JNI frame, and
    /// `surface` a live `android.view.Surface` local reference from it.
    unsafe fn from_surface(env: *mut jni::sys::JNIEnv, surface: jni::sys::jobject) -> Option<Self> {
        // SAFETY: the caller's JNI frame guarantees both arguments.
        let window = unsafe { ANativeWindow_fromSurface(env, surface) };
        std::ptr::NonNull::new(window).map(|window| Self { window })
    }

    /// An `ANativeWindow` reference the caller already holds, taken over.
    ///
    /// # Safety
    /// `window` must be a live `ANativeWindow` reference the caller owns, and
    /// the caller must not release it afterwards.
    unsafe fn from_raw(window: std::ptr::NonNull<std::ffi::c_void>) -> Self {
        Self { window }
    }

    /// The window as the renderer's surface target.
    ///
    /// # Safety
    /// A reference to this window must stay alive for as long as a surface
    /// made from it exists (the `Arc` this was reached through is enough).
    unsafe fn target(&self) -> susanoo_render::AndroidWindow {
        // SAFETY: this object holds a live reference, as documented.
        unsafe { susanoo_render::AndroidWindow::from_raw(self.window) }
    }
}

#[cfg(target_os = "android")]
impl Drop for NativeWindow {
    fn drop(&mut self) {
        // SAFETY: this is the reference `ANativeWindow_fromSurface` (or the
        // caller of `from_raw`) owned.
        unsafe { ANativeWindow_release(self.window.as_ptr()) };
    }
}

#[cfg(target_os = "android")]
#[link(name = "android")]
unsafe extern "C" {
    fn ANativeWindow_fromSurface(
        env: *mut jni::sys::JNIEnv,
        surface: jni::sys::jobject,
    ) -> *mut std::ffi::c_void;
    fn ANativeWindow_release(window: *mut std::ffi::c_void);
}

/* ---- the process's one primary target ---------------------------------- */

/// The attached surface, if any. One per process: the game has one screen.
#[cfg(target_os = "android")]
static SLOTS: Mutex<Slots<NativeWindow>> = Mutex::new(Slots::new());

#[cfg(target_os = "android")]
fn slots() -> std::sync::MutexGuard<'static, Slots<NativeWindow>> {
    SLOTS.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The current attachment, as the presenter needs it: generation, size and a
/// shared reference to the owned window.
#[cfg(target_os = "android")]
pub(crate) struct Target {
    pub(crate) generation: u64,
    pub(crate) size: (u32, u32),
    pub(crate) window: Arc<NativeWindow>,
}

/// The renderer's surface target for an attachment.
///
/// # Safety
/// The caller must keep `target.window` alive for as long as the surface
/// exists.
#[cfg(target_os = "android")]
pub(crate) unsafe fn android_window(target: &Target) -> susanoo_render::AndroidWindow {
    // SAFETY: the caller keeps the `Arc` (or another reference) alive.
    unsafe { target.window.target() }
}

/// The attached target, when there is one.
#[cfg(target_os = "android")]
pub(crate) fn target() -> Option<Target> {
    slots().current().map(|(generation, size, window)| Target {
        generation,
        size,
        window,
    })
}

/// Attaches the game's picture to the `ANativeWindow` behind a Java `Surface`.
///
/// This acquires the window's platform reference (it is released when the
/// surface is detached and the presenter lets go of it), proves a backend can
/// present on it and hands the device to the first frame. Answers whether the
/// picture will be presented; `false` means the surface was refused (no
/// backend, no presentable configuration, a stale generation) and the caller
/// must not start the engine on it.
///
/// # Safety
/// `env` must be the current thread's `JNIEnv` from a live JNI frame, and
/// `surface` a live `android.view.Surface` local reference from it. Both are
/// only used during the call.
#[cfg(target_os = "android")]
pub unsafe fn attach_from_surface(
    env: *mut jni::sys::JNIEnv,
    surface: jni::sys::jobject,
    width: u32,
    height: u32,
    generation: u64,
) -> bool {
    // SAFETY: the caller holds the JNI frame.
    let Some(window) = (unsafe { NativeWindow::from_surface(env, surface) }) else {
        crate::host::log("main surface: the Java Surface has no ANativeWindow");
        return false;
    };
    attach_owned(window, width, height, generation)
}

/// Attaches the game's picture to an `ANativeWindow` the caller holds.
///
/// Exactly [`attach_from_surface`], for a caller that already acquired the
/// window: the reference is transferred to this module (and released when the
/// surface is detached and the presenter lets go of it).
///
/// # Safety
/// `window` must be NULL or a live `ANativeWindow` reference the caller owns,
/// which it must not release afterwards.
#[cfg(target_os = "android")]
pub unsafe fn attach_native_window(
    window: *mut std::ffi::c_void,
    width: u32,
    height: u32,
    generation: u64,
) -> bool {
    let Some(window) = std::ptr::NonNull::new(window) else {
        crate::host::log("main surface: no ANativeWindow to attach");
        return false;
    };
    // SAFETY: the caller transfers its reference.
    let window = unsafe { NativeWindow::from_raw(window) };
    attach_owned(window, width, height, generation)
}

/// The shared attach path, with an owned window.
#[cfg(target_os = "android")]
fn attach_owned(window: NativeWindow, width: u32, height: u32, generation: u64) -> bool {
    let window = Arc::new(window);
    {
        let mut slots = slots();
        if !slots.begin(generation) {
            // The handle goes out of scope with the claim: released.
            crate::host::log(&format!(
                "main surface: generation {generation} is stale (last {}); ignoring it",
                slots.last
            ));
            return false;
        }
    }
    if !crate::render::wants_presenting() {
        slots().give_up(generation);
        crate::host::log("main surface: the render mode is off; no picture will be presented");
        return false;
    }
    if crate::render::has_device() {
        if !crate::render::presenting() {
            // A device was opened before any surface existed (the engine
            // started too early): its backend was never checked against a
            // window. The swapchain is made on it by the first present, and a
            // refusal is logged there.
            crate::host::log(
                "main surface: a device is already open; the surface will be made on it",
            );
            crate::render::mark_presenting();
        }
    } else if !probe(Arc::clone(&window), width, height) {
        slots().give_up(generation);
        return false;
    }
    let installed = slots().commit(generation, width, height, window);
    match installed {
        Installed::Now { previous } => {
            // The old handle is released outside the lock: the presenter may
            // still hold it for the frame it is drawing.
            drop(previous);
            crate::host::log(&format!(
                "main surface: attached generation {generation} at {width}x{height}"
            ));
            true
        }
        Installed::Stale(window) => {
            drop(window);
            crate::host::log(&format!(
                "main surface: generation {generation} went stale while the device opened"
            ));
            false
        }
    }
}

/// Opens the run's first device for the native window, on a thread of its own:
/// an adapter is enumerated there and never on a thread that already owns a
/// device (`render::shadow`). The window's reference is kept for the surface
/// the probe makes, and until the thread is joined.
#[cfg(target_os = "android")]
fn probe(window: Arc<NativeWindow>, width: u32, height: u32) -> bool {
    let (width, height) = (width.max(1), height.max(1));
    let order = crate::render::backend_order();
    let opened = crate::render::probe_on_thread("susanoo-native-probe", move || {
        // SAFETY: `window` is this closure's own reference; the surface it
        // makes is dropped before the closure returns.
        let target = unsafe { window.target() };
        susanoo_render::Gpu::for_android_window(&order, target, width, height)
            .map_err(|error| error.to_string())
    });
    match opened {
        Ok(gpu) => {
            crate::host::log(&format!(
                "render: presenting with {}: the driver accepts a surface for the game's window",
                gpu.info.backend
            ));
            crate::render::install_probed(gpu);
            true
        }
        Err(error) => {
            crate::host::log(&format!(
                "render: no surface on any backend for the game's window ({error})"
            ));
            false
        }
    }
}

/// The attached surface changed size (a rotation, split-screen): keep the
/// device and the swapchain, and fit the next picture to the new size.
///
/// A stale generation is ignored, as is a `0` from a surface that is not laid
/// out yet.
#[cfg(target_os = "android")]
pub fn resize(generation: u64, width: u32, height: u32) -> bool {
    slots().resize(generation, width, height)
}

/// The surface went away: the presenter drops its swapchain and its reference
/// to the window *now*, while the platform window still exists (a swapchain
/// must never outlive the handle it presents into). A stale generation does
/// nothing.
#[cfg(target_os = "android")]
pub fn detach(generation: u64) {
    let window = slots().detach(generation);
    let Some(window) = window else {
        return;
    };
    crate::render::native_detached(generation);
    drop(window);
    crate::host::log(&format!("main surface: generation {generation} detached"));
}

/// The attached size in physical pixels, when a surface is attached.
#[cfg(target_os = "android")]
pub fn size() -> Option<(u32, u32)> {
    slots().size()
}

/// The attached generation ([`NO_GENERATION`] when nothing is).
#[cfg(target_os = "android")]
pub fn generation() -> u64 {
    slots().generation()
}

/// Whether the game's picture has a native surface to present into.
#[cfg(target_os = "android")]
pub fn attached() -> bool {
    slots().current().is_some()
}

/// Whether a surface attach is probing a device right now: a generation is
/// claimed and its device is being opened, so no device of the window exists
/// yet. A renderer must not open one of its own meanwhile — the probe's device
/// is the one proved to present on this window — and a texture limit asked for
/// now is a guess until the probe lands.
#[cfg(target_os = "android")]
pub fn attaching() -> bool {
    slots().pending.is_some()
}

/* ---- the desktop: there is no such target ------------------------------ */

/// The desktop has no native game surface: a headless run presents nothing.
#[cfg(not(target_os = "android"))]
pub fn resize(_generation: u64, _width: u32, _height: u32) -> bool {
    false
}

/// The desktop has no native game surface.
#[cfg(not(target_os = "android"))]
pub fn detach(_generation: u64) {}

/// The desktop has no native game surface.
#[cfg(not(target_os = "android"))]
pub fn size() -> Option<(u32, u32)> {
    None
}

/// The desktop has no native game surface.
#[cfg(not(target_os = "android"))]
pub fn generation() -> u64 {
    NO_GENERATION
}

/// The desktop has no native game surface.
#[cfg(not(target_os = "android"))]
pub fn attached() -> bool {
    false
}

/// The desktop has no native game surface, so no attach is ever probing one.
#[cfg(not(target_os = "android"))]
pub fn attaching() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, Weak};

    /// A platform handle whose lifetime is observable, so the release rules can
    /// be checked without JNI or a GPU. The desktop's `Slots` are the same code
    /// the Android one runs.
    struct Handle;

    /// A handle and a way to see whether it is still alive.
    fn handle() -> (Arc<Handle>, Weak<Handle>) {
        let handle = Arc::new(Handle);
        let weak = Arc::downgrade(&handle);
        (handle, weak)
    }

    #[test]
    fn a_new_generation_replaces_the_attachment_and_hands_the_old_one_back() {
        let mut slots = Slots::new();
        let (first, _) = handle();
        assert!(slots.begin(1));
        assert!(matches!(
            slots.commit(1, 1080, 2404, Arc::clone(&first)),
            Installed::Now { previous: None }
        ));

        let (second, _) = handle();
        assert!(slots.begin(2));
        let Installed::Now { previous } = slots.commit(2, 2404, 1080, Arc::clone(&second)) else {
            panic!("a newer generation attaches");
        };
        let previous = previous.expect("the replaced handle is handed back");
        assert!(Arc::ptr_eq(&previous, &first));
        assert!(!Arc::ptr_eq(&previous, &second));
        assert_eq!(slots.generation(), 2);
        assert_eq!(slots.size(), Some((2404, 1080)));
        drop(previous);
        drop(first);
        drop(second);
    }

    #[test]
    fn a_stale_attachment_is_refused_before_any_device_work() {
        let mut slots = Slots::new();
        let (window, _) = handle();
        assert!(slots.begin(2));
        assert!(matches!(
            slots.commit(2, 1080, 2404, window),
            Installed::Now { .. }
        ));
        assert!(!slots.begin(2), "an equal generation is stale");
        assert!(!slots.begin(1), "an older generation is stale");
        let (stale, stale_alive) = handle();
        let Installed::Stale(returned) = slots.commit(1, 100, 100, Arc::clone(&stale)) else {
            panic!("an older generation is stale");
        };
        assert!(Arc::ptr_eq(&returned, &stale));
        drop(returned);
        drop(stale);
        assert!(stale_alive.upgrade().is_none(), "the stale handle is freed");
        assert_eq!(slots.size(), Some((1080, 2404)), "the size did not change");
        assert_eq!(slots.generation(), 2);
    }

    #[test]
    fn a_generation_cancelled_while_the_device_opens_is_never_installed() {
        // `surfaceDestroyed` arrives while the probe runs: the attach must not
        // bring the destroyed window back.
        let mut slots = Slots::new();
        assert!(slots.begin(1));
        assert!(slots.detach(1).is_none());
        let (window, alive) = handle();
        let Installed::Stale(returned) = slots.commit(1, 1080, 2404, Arc::clone(&window)) else {
            panic!("the cancelled generation is stale");
        };
        assert!(Arc::ptr_eq(&returned, &window));
        drop(returned);
        drop(window);
        assert!(alive.upgrade().is_none(), "the cancelled handle is freed");
        assert!(slots.current().is_none());
        assert!(!slots.begin(1), "a destroyed generation stays stale");
    }

    #[test]
    fn a_failed_attach_can_be_retried_under_the_same_generation() {
        let mut slots = Slots::new();
        assert!(slots.begin(1));
        slots.give_up(1);
        assert!(slots.begin(1), "the surface was refused; it may come back");
        let (window, _) = handle();
        assert!(matches!(
            slots.commit(1, 1080, 2404, window),
            Installed::Now { .. }
        ));
    }

    #[test]
    fn an_attach_superseded_while_its_device_opens_is_released() {
        // Two `surfaceCreated` calls overlap (the platform usually serialises
        // them, but nothing here may rely on that): the older one must never
        // install, and its handle must be released.
        let mut slots = Slots::new();
        assert!(slots.begin(1));
        assert!(slots.begin(2));
        let (older, older_alive) = handle();
        let Installed::Stale(returned) = slots.commit(1, 1080, 2404, Arc::clone(&older)) else {
            panic!("a superseded attach is stale");
        };
        assert!(Arc::ptr_eq(&returned, &older));
        drop(returned);
        drop(older);
        assert!(older_alive.upgrade().is_none());

        let (newer, _) = handle();
        assert!(matches!(
            slots.commit(2, 2404, 1080, newer),
            Installed::Now { previous: None }
        ));
        assert_eq!(slots.generation(), 2);
    }

    #[test]
    fn a_detach_on_another_thread_cancels_the_attach_in_flight() {
        // The Kotlin UI thread destroying the surface while a background thread
        // is still inside `attach` (opening a device): the attach must answer
        // "stale" and release the window, never install a destroyed surface.
        use std::sync::mpsc;

        let slots = Arc::new(Mutex::new(Slots::new()));
        let (claimed, claimed_rx) = mpsc::channel();
        let (resume, resume_rx) = mpsc::channel();
        let worker = {
            let slots = Arc::clone(&slots);
            std::thread::spawn(move || {
                assert!(slots.lock().unwrap().begin(7));
                claimed.send(()).unwrap();
                resume_rx.recv().unwrap();
                let (window, alive) = handle();
                let installed = slots.lock().unwrap().commit(7, 1080, 2404, window);
                (installed, alive)
            })
        };
        claimed_rx.recv().unwrap();
        assert!(
            slots.lock().unwrap().detach(7).is_none(),
            "nothing was attached yet, but the claim is cancelled"
        );
        resume.send(()).unwrap();
        let (installed, alive) = worker.join().unwrap();
        let Installed::Stale(returned) = installed else {
            panic!("the destroyed surface must not install");
        };
        drop(returned);
        assert!(alive.upgrade().is_none(), "the window is released");
        let mut slots = slots.lock().unwrap();
        assert!(slots.current().is_none());
        assert!(!slots.begin(7), "generation 7 can never return");
    }

    #[test]
    fn a_resize_that_overtakes_the_attach_is_used_when_it_commits() {
        let mut slots = Slots::new();
        assert!(slots.begin(1));
        assert!(slots.resize(1, 2404, 1080), "kept for the commit");
        assert!(!slots.resize(2, 100, 100), "not the pending generation");
        let (window, _) = handle();
        assert!(matches!(
            slots.commit(1, 1080, 2404, window),
            Installed::Now { .. }
        ));
        assert_eq!(slots.size(), Some((2404, 1080)));
    }

    #[test]
    fn a_resize_only_applies_to_the_attached_generation() {
        let mut slots = Slots::new();
        assert!(slots.begin(1));
        let (window, _) = handle();
        assert!(matches!(
            slots.commit(1, 1080, 2404, window),
            Installed::Now { .. }
        ));
        assert!(slots.resize(1, 2404, 1080));
        assert_eq!(slots.size(), Some((2404, 1080)));
        assert!(!slots.resize(2, 100, 100), "not the attached generation");
        assert_eq!(slots.size(), Some((2404, 1080)));
        assert!(!slots.resize(1, 0, 1080), "a surface not laid out yet");
        assert!(!slots.resize(1, 2404, 0));
        assert_eq!(slots.size(), Some((2404, 1080)));
        assert!(slots.resize(1, 2404, 1080), "the same size is a no-op");
    }

    #[test]
    fn a_stale_detach_does_not_take_the_new_surface_down() {
        let mut slots = Slots::new();
        let (window, alive) = handle();
        assert!(slots.begin(2));
        assert!(matches!(
            slots.commit(2, 1080, 2404, window),
            Installed::Now { .. }
        ));
        assert!(slots.detach(1).is_none(), "an older generation is stale");
        assert!(slots.current().is_some(), "the new surface stays attached");
        let released = slots.detach(2).expect("the attached generation");
        assert!(slots.size().is_none());
        assert_eq!(slots.generation(), NO_GENERATION);
        assert!(slots.detach(2).is_none(), "detaching twice is a no-op");
        drop(released);
        assert!(alive.upgrade().is_none(), "the window is released once");
    }

    #[test]
    fn a_held_snapshot_outlives_a_detach() {
        // What the presenter does: it copies the target while it presents, and
        // a detach on the JNI thread may drop the module's reference meanwhile.
        let mut slots = Slots::new();
        let (window, alive) = handle();
        assert!(slots.begin(1));
        assert!(matches!(
            slots.commit(1, 1080, 2404, window.clone()),
            Installed::Now { .. }
        ));
        let (generation, size, snapshot) = slots.current().expect("attached");
        let released = slots.detach(1).expect("the attached generation");
        drop(window);
        drop(released);
        assert_eq!(generation, 1);
        assert_eq!(size, (1080, 2404));
        assert!(
            alive.upgrade().is_some(),
            "the presenter's reference keeps it"
        );
        drop(snapshot);
        assert!(alive.upgrade().is_none(), "the last reference releases it");
    }
}
