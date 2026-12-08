//! The run's synchronisation state, ported from `eventthread.cpp`: the
//! `SyncPoint` the RGSS and audio threads wait on, the five flags
//! `RGSSThreadData` carried between the engine's threads, and the two coalesced
//! window-size messages `Graphics::checkResize` polls.
//!
//! the old host ABI is the ABI (`MkxpzHostSync`). The engine creates one of
//! these per run, in `RGSSThreadData`, and keeps nothing of it: `eventthread.h`
//! holds the handle and one table call per operation, so `Graphics`, `main.cpp`
//! and the run's checks (`eventthread.cpp`) call the same shapes they called
//! before.
//!
//! **The order is the C++ one**, and it is what makes the handshake work:
//!
//! * [`EngineSync::halt`] locks the reply gate *before* the main gate, then
//!   waits for the RGSS thread to unlock the reply — that unlock *is* the ack,
//!   and the RGSS thread does it at a frame boundary (`Graphics::checkSyncLock`
//!   asks [`EngineSync::main_sync_locked`] first) — and only then locks the
//!   secondary gate, so the threads behind the RGSS thread are stopped once it
//!   is asleep and no deadlock is possible;
//! * [`EngineSync::resume`] unlocks the main gate (one waiter: the RGSS thread)
//!   and then the secondary gate (every waiter).
//!
//! Nothing here throws, and nothing here calls the engine: a call waits at most
//! for another thread of this process, as it did in C++. That is why a C++
//! exception cannot cross it — there is no call back into C++ at all.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;

/// `MkxpzSyncFlag` from the old host ABI: the flags `RGSSThreadData` used
/// to hold as `AtomicFlag`s.
pub mod flag {
    /// Asked by the main thread, answered by the RGSS thread when it is done.
    pub const TERM: i32 = 0;
    pub const TERM_ACK: i32 = 1;
    /// F12: a reset was asked for, and its release (`RESET_FINISH`).
    pub const RESET: i32 = 2;
    pub const RESET_FINISH: i32 = 3;
    /// A resize, a reposition or a centre request is being applied.
    pub const WINDOW_ADJUST: i32 = 4;
}

/// `MkxpzSyncSize` from the old host ABI: the two coalesced messages.
pub mod size {
    /// The window's size in pixels, and the drawable's.
    pub const WINDOW: i32 = 0;
    pub const DRAWABLE: i32 = 1;
}

/// A lock that survives a panic elsewhere on the thread that held it: the
/// engine's threads are foreign to Rust, and a poisoned mutex here would only
/// turn one failure into two.
fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// One of `SyncPoint`'s three gates (`SyncPoint::Util`): the flag the threads
/// test, the mutex a waiter sleeps on and the wake-up that clears it.
#[derive(Default)]
struct Gate {
    locked: AtomicBool,
    mutex: Mutex<()>,
    cond: Condvar,
}

impl Gate {
    fn locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    /// Taken by the thread that stops the others; it does not block.
    fn lock(&self) {
        self.locked.store(true, Ordering::SeqCst);
    }

    /// Cleared and its waiters woken: one of them (`multi` false: the RGSS
    /// thread, which is the only one on that gate) or all of them.
    fn unlock(&self, multi: bool) {
        {
            let _held = guard(&self.mutex);
            self.locked.store(false, Ordering::SeqCst);
        }
        if multi {
            self.cond.notify_all();
        } else {
            self.cond.notify_one();
        }
    }

    /// Blocks until another thread unlocks the gate. A wake-up that arrives
    /// between the test and the sleep is not lost: the flag is tested and
    /// cleared under the mutex the unlocker takes.
    fn wait_for_unlock(&self) {
        let mut held = guard(&self.mutex);
        while self.locked() {
            held = self
                .cond
                .wait(held)
                .unwrap_or_else(|poison| poison.into_inner());
        }
    }
}

/// One of the two `UnidirMessage<Vec2i>`s: the sender's value waits until the
/// receiver polls it, and two posts before a poll collapse into the second.
#[derive(Default)]
struct Message {
    state: Mutex<MessageState>,
}

#[derive(Default)]
struct MessageState {
    changed: bool,
    value: (i32, i32),
}

impl Message {
    fn post(&self, value: (i32, i32)) {
        let mut state = guard(&self.state);
        state.changed = true;
        state.value = value;
    }

    fn poll(&self) -> Option<(i32, i32)> {
        let mut state = guard(&self.state);
        if !state.changed {
            return None;
        }
        state.changed = false;
        Some(state.value)
    }
}

/// Everything one run's threads set for each other (`RGSSThreadData`'s
/// `SyncPoint`, its five flags and its two size messages).
#[derive(Default)]
pub struct EngineSync {
    /// The gate the RGSS thread sleeps on while the app is in the background.
    main_sync: Gate,
    /// The RGSS thread's answer: it unlocks this, the loop stops waiting.
    reply: Gate,
    /// The gate the threads behind the RGSS thread sleep on.
    secondary: Gate,
    term: AtomicBool,
    term_ack: AtomicBool,
    reset: AtomicBool,
    reset_finish: AtomicBool,
    window_adjust: AtomicBool,
    /// The RGSS thread has finished and will never answer a halt again.
    rgss_gone: AtomicBool,
    window_size: Message,
    drawable_size: Message,
}

impl EngineSync {
    /// Stops the engine's threads for as long as the app is in the background
    /// (`SyncPoint::haltThreads`): blocks until the RGSS thread reported back.
    ///
    /// A run whose RGSS thread is already gone has nobody to report: the gate is
    /// unlocked at once instead of waiting for a thread that will never reach a
    /// frame boundary again. That window is narrow (the loop is ending, and the
    /// platform's background event can still arrive before it does) and would
    /// otherwise hang the event thread for good.
    pub fn halt(&self) {
        if self.main_sync.locked() {
            return;
        }
        // Before the main gate, so that an RGSS thread already on its way into
        // the wait cannot miss the reply.
        self.reply.lock();
        self.main_sync.lock();
        if self.rgss_gone.load(Ordering::SeqCst) {
            // Nobody will answer: the acknowledgement is already here.
            self.reply.unlock(false);
        } else {
            self.reply.wait_for_unlock();
        }
        // The RGSS thread sleeps now, so the threads behind it can be stopped
        // without a deadlock.
        self.secondary.lock();
    }

    /// The RGSS thread is finished (`rgssThreadFun` is past its last frame):
    /// there is nothing left to halt or to acknowledge, and a halt that is
    /// already waiting for that acknowledgement is released.
    pub fn rgss_finished(&self) {
        self.rgss_gone.store(true, Ordering::SeqCst);
        // A no-op when the loop is not halted; a wake-up for the halt that is.
        self.reply.unlock(false);
    }

    /// Lets the engine's threads run again (`SyncPoint::resumeThreads`), and
    /// does nothing when they were never halted.
    pub fn resume(&self) {
        if !self.main_sync.locked() {
            return;
        }
        self.main_sync.unlock(false);
        self.secondary.unlock(true);
    }

    /// Whether the RGSS thread has to stop at its next frame boundary.
    pub fn main_sync_locked(&self) -> bool {
        self.main_sync.locked()
    }

    /// The RGSS thread's side of the halt (`SyncPoint::waitMainSync`): it
    /// acknowledges, then sleeps until the app is in the foreground again.
    pub fn wait_main_sync(&self) {
        self.reply.unlock(false);
        self.main_sync.wait_for_unlock();
    }

    /// A thread behind the RGSS thread sleeps while the app is in the
    /// background (`SyncPoint::passSecondarySync`).
    pub fn pass_secondary_sync(&self) {
        if !self.secondary.locked() {
            return;
        }
        self.secondary.wait_for_unlock();
    }

    /// One of [`flag`], set or cleared.
    pub fn set_flag(&self, flag: i32, value: bool) {
        if let Some(flag) = self.flag(flag) {
            flag.store(value, Ordering::SeqCst);
        }
    }

    /// One of [`flag`], read.
    pub fn get_flag(&self, flag: i32) -> bool {
        self.flag(flag)
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    /// Blocks while one of [`flag`] is set (`AtomicFlag::wait`).
    pub fn wait_flag(&self, flag: i32) {
        if let Some(flag) = self.flag(flag) {
            while flag.load(Ordering::SeqCst) {
                thread::yield_now();
            }
        }
    }

    /// Posts one of [`size`]: the value waits for the RGSS thread's poll.
    pub fn post_size(&self, size: i32, width: i32, height: i32) {
        if let Some(message) = self.message(size) {
            message.post((width, height));
        }
    }

    /// Takes one of [`size`] if it changed since the last poll.
    pub fn poll_size(&self, size: i32) -> Option<(i32, i32)> {
        self.message(size).and_then(Message::poll)
    }

    fn flag(&self, flag: i32) -> Option<&AtomicBool> {
        match flag {
            flag::TERM => Some(&self.term),
            flag::TERM_ACK => Some(&self.term_ack),
            flag::RESET => Some(&self.reset),
            flag::RESET_FINISH => Some(&self.reset_finish),
            flag::WINDOW_ADJUST => Some(&self.window_adjust),
            _ => None,
        }
    }

    fn message(&self, size: i32) -> Option<&Message> {
        match size {
            size::WINDOW => Some(&self.window_size),
            size::DRAWABLE => Some(&self.drawable_size),
            _ => None,
        }
    }
}

/* ---- the engine's table ------------------------------------------------- */

/// `MkxpzHostSync` from the old host ABI: what the engine's C++ calls.
#[repr(C)]
pub struct HostSync {
    pub(crate) create: unsafe extern "C" fn() -> *mut c_void,
    pub(crate) destroy: unsafe extern "C" fn(*mut c_void),
    pub(crate) set_flag: unsafe extern "C" fn(*mut c_void, i32, i32),
    pub(crate) flag: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    pub(crate) wait_flag: unsafe extern "C" fn(*mut c_void, i32),
    pub(crate) halt: unsafe extern "C" fn(*mut c_void),
    pub(crate) resume: unsafe extern "C" fn(*mut c_void),
    pub(crate) main_sync_locked: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(crate) wait_main_sync: unsafe extern "C" fn(*mut c_void),
    pub(crate) pass_secondary_sync: unsafe extern "C" fn(*mut c_void),
    pub(crate) post_size: unsafe extern "C" fn(*mut c_void, i32, i32, i32),
    pub(crate) poll_size: unsafe extern "C" fn(*mut c_void, i32, *mut i32, *mut i32) -> i32,
}

/// The table the engine reaches one run's sync state through.
pub const HOST_SYNC: HostSync = HostSync {
    create,
    destroy,
    set_flag,
    flag,
    wait_flag,
    halt,
    resume,
    main_sync_locked,
    wait_main_sync,
    pass_secondary_sync,
    post_size,
    poll_size,
};

/// The state behind a handle the engine passed back, or `None` for NULL.
///
/// # Safety
/// `sync` is a handle `create` handed out and `destroy` has not taken yet.
unsafe fn state<'a>(sync: *mut c_void) -> Option<&'a EngineSync> {
    unsafe { sync.cast::<EngineSync>().as_ref() }
}

/// The RGSS thread has finished: a halt that arrives after this must not wait
/// for the acknowledgement that thread will never send.
///
/// Called by the RGSS thread itself, once the script runner is done and it can
/// no longer reach a frame boundary (`startup_host::rgss_thread`).
pub(crate) fn mark_rgss_finished(sync: *mut c_void) {
    // SAFETY: `sync` is the run's handle, alive until the run ends.
    if let Some(sync) = unsafe { state(sync) } {
        sync.rgss_finished();
    }
}

unsafe extern "C" fn create() -> *mut c_void {
    Box::into_raw(Box::new(EngineSync::default())).cast()
}

unsafe extern "C" fn destroy(sync: *mut c_void) {
    if !sync.is_null() {
        // SAFETY: `create` handed this pointer out and `destroy` is called once.
        drop(unsafe { Box::from_raw(sync.cast::<EngineSync>()) });
    }
}

unsafe extern "C" fn set_flag(sync: *mut c_void, flag: i32, value: i32) {
    // SAFETY: as `state` documents.
    if let Some(sync) = unsafe { state(sync) } {
        sync.set_flag(flag, value != 0);
    }
}

unsafe extern "C" fn flag(sync: *mut c_void, flag: i32) -> c_int {
    // SAFETY: as `state` documents.
    match unsafe { state(sync) } {
        Some(sync) if sync.get_flag(flag) => 1,
        _ => 0,
    }
}

unsafe extern "C" fn wait_flag(sync: *mut c_void, flag: i32) {
    // SAFETY: as `state` documents.
    if let Some(sync) = unsafe { state(sync) } {
        sync.wait_flag(flag);
    }
}

unsafe extern "C" fn halt(sync: *mut c_void) {
    // SAFETY: as `state` documents.
    if let Some(sync) = unsafe { state(sync) } {
        sync.halt();
    }
}

unsafe extern "C" fn resume(sync: *mut c_void) {
    // SAFETY: as `state` documents.
    if let Some(sync) = unsafe { state(sync) } {
        sync.resume();
    }
}

unsafe extern "C" fn main_sync_locked(sync: *mut c_void) -> c_int {
    // SAFETY: as `state` documents.
    match unsafe { state(sync) } {
        Some(sync) if sync.main_sync_locked() => 1,
        _ => 0,
    }
}

unsafe extern "C" fn wait_main_sync(sync: *mut c_void) {
    // SAFETY: as `state` documents.
    if let Some(sync) = unsafe { state(sync) } {
        sync.wait_main_sync();
    }
}

unsafe extern "C" fn pass_secondary_sync(sync: *mut c_void) {
    // SAFETY: as `state` documents.
    if let Some(sync) = unsafe { state(sync) } {
        sync.pass_secondary_sync();
    }
}

unsafe extern "C" fn post_size(sync: *mut c_void, size: i32, width: i32, height: i32) {
    // SAFETY: as `state` documents.
    if let Some(sync) = unsafe { state(sync) } {
        sync.post_size(size, width, height);
    }
}

unsafe extern "C" fn poll_size(
    sync: *mut c_void,
    size: i32,
    width: *mut i32,
    height: *mut i32,
) -> c_int {
    if width.is_null() || height.is_null() {
        return 0;
    }
    // SAFETY: as `state` documents. The message is taken only when it can be
    // written somewhere: a caller that passed no room does not lose it.
    let Some((w, h)) = (unsafe { state(sync) }).and_then(|sync| sync.poll_size(size)) else {
        return 0;
    };
    // SAFETY: writable, as the ABI declares.
    unsafe {
        *width = w;
        *height = h;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::{Duration, Instant};

    /// How long a test waits for a thread it expects to be woken: long enough
    /// not to be flaky on a loaded machine, short enough to fail the run.
    const WOKEN: Duration = Duration::from_secs(5);
    /// How long a test watches a thread it expects to stay blocked. It is not a
    /// proof of a deadlock, only that the halt holds the thread long enough for
    /// the assertion that follows.
    const STILL_BLOCKED: Duration = Duration::from_millis(50);

    /// The RGSS thread's report at a frame boundary: it stops only when the
    /// halt has already locked, as `Graphics::checkSyncLock` does.
    fn report_at_frame_boundary(sync: &EngineSync) {
        let deadline = Instant::now() + WOKEN;
        while !sync.main_sync_locked() {
            assert!(Instant::now() < deadline, "the halt never started");
            thread::yield_now();
        }
        sync.wait_main_sync();
    }

    #[test]
    fn a_halt_waits_for_the_rgss_thread_and_a_resume_releases_it() {
        let sync = Arc::new(EngineSync::default());
        let (released_tx, released_rx) = mpsc::channel();
        let rgss = {
            let sync = Arc::clone(&sync);
            thread::spawn(move || {
                report_at_frame_boundary(&sync);
                released_tx.send(()).ok();
            })
        };

        // Both before and after: the flag is the RGSS thread's to read.
        assert!(!sync.main_sync_locked());
        sync.halt();
        assert!(sync.main_sync_locked());
        // The RGSS thread reported and is asleep now.
        assert_eq!(
            released_rx.recv_timeout(STILL_BLOCKED),
            Err(RecvTimeoutError::Timeout)
        );

        sync.resume();
        assert!(!sync.main_sync_locked());
        assert_eq!(released_rx.recv_timeout(WOKEN), Ok(()));
        rgss.join().expect("the RGSS thread panicked");
    }

    #[test]
    fn a_second_halt_and_a_resume_that_was_not_asked_for_do_nothing() {
        let sync = EngineSync::default();
        // Not halted: a resume wakes nobody and keeps nobody waiting.
        sync.resume();
        assert!(!sync.main_sync_locked());

        let sync = Arc::new(sync);
        let (released_tx, released_rx) = mpsc::channel();
        let rgss = {
            let sync = Arc::clone(&sync);
            thread::spawn(move || {
                report_at_frame_boundary(&sync);
                released_tx.send(()).ok();
            })
        };
        sync.halt();
        // A second halt returns at once: the threads are asleep already.
        sync.halt();
        assert!(sync.main_sync_locked());
        sync.resume();
        assert_eq!(released_rx.recv_timeout(WOKEN), Ok(()));
        rgss.join().expect("the RGSS thread panicked");
    }

    #[test]
    fn a_secondary_thread_is_stopped_by_the_halt_and_woken_by_the_resume() {
        let sync = Arc::new(EngineSync::default());
        let (released_tx, released_rx) = mpsc::channel();
        let rgss = {
            let sync = Arc::clone(&sync);
            thread::spawn(move || {
                report_at_frame_boundary(&sync);
                released_tx.send(()).ok();
            })
        };
        sync.halt();
        assert!(sync.main_sync_locked());

        // A thread behind the RGSS thread: it sleeps until the app is back.
        let (secondary_tx, secondary_rx) = mpsc::channel();
        let secondary = {
            let sync = Arc::clone(&sync);
            thread::spawn(move || {
                sync.pass_secondary_sync();
                secondary_tx.send(()).ok();
            })
        };
        assert_eq!(
            secondary_rx.recv_timeout(STILL_BLOCKED),
            Err(RecvTimeoutError::Timeout)
        );

        sync.resume();
        assert_eq!(secondary_rx.recv_timeout(WOKEN), Ok(()));
        assert_eq!(released_rx.recv_timeout(WOKEN), Ok(()));
        secondary.join().expect("the secondary thread panicked");
        rgss.join().expect("the RGSS thread panicked");
    }

    #[test]
    fn a_secondary_thread_runs_when_nothing_is_halted() {
        let sync = EngineSync::default();
        // A no-op when the app was never in the background: it must not block.
        sync.pass_secondary_sync();
    }

    #[test]
    fn a_halt_after_the_rgss_thread_ended_does_not_wait_for_it() {
        // The window: the script runner has finished (so no frame boundary will
        // ever be reached again) and the platform's background event still
        // arrives before the event loop ends. A halt that waited for the ack
        // would hang the event thread for good.
        let sync = Arc::new(EngineSync::default());
        sync.rgss_finished();

        let (halted_tx, halted_rx) = mpsc::channel();
        let halt = {
            let sync = Arc::clone(&sync);
            thread::spawn(move || {
                sync.halt();
                halted_tx.send(()).ok();
            })
        };
        assert_eq!(
            halted_rx.recv_timeout(WOKEN),
            Ok(()),
            "the halt waits for an acknowledgement nobody will send"
        );
        assert!(sync.main_sync_locked());
        // ...and the app coming back still resumes the threads behind it.
        sync.resume();
        assert!(!sync.main_sync_locked());
        halt.join().expect("the halt thread panicked");
    }

    #[test]
    fn a_halt_already_waiting_is_released_when_the_rgss_thread_ends() {
        let sync = Arc::new(EngineSync::default());
        let (halted_tx, halted_rx) = mpsc::channel();
        let halt = {
            let sync = Arc::clone(&sync);
            thread::spawn(move || {
                sync.halt();
                halted_tx.send(()).ok();
            })
        };
        // The halt is waiting for a frame boundary that this run will never
        // reach: the RGSS thread ends instead.
        let deadline = Instant::now() + WOKEN;
        while !sync.main_sync_locked() {
            assert!(Instant::now() < deadline, "the halt never started");
            thread::yield_now();
        }
        sync.rgss_finished();
        assert_eq!(halted_rx.recv_timeout(WOKEN), Ok(()));
        sync.resume();
        halt.join().expect("the halt thread panicked");
    }

    #[test]
    fn the_flags_are_set_cleared_and_waited_on() {
        let sync = EngineSync::default();
        assert!(!sync.get_flag(flag::TERM));
        sync.set_flag(flag::TERM, true);
        assert!(sync.get_flag(flag::TERM));
        sync.set_flag(flag::TERM, false);
        assert!(!sync.get_flag(flag::TERM));

        // Every flag is its own.
        sync.set_flag(flag::RESET, true);
        assert!(sync.get_flag(flag::RESET));
        assert!(!sync.get_flag(flag::RESET_FINISH));
        assert!(!sync.get_flag(flag::WINDOW_ADJUST));

        // Waiting returns once another thread clears it.
        let sync = Arc::new(sync);
        sync.set_flag(flag::WINDOW_ADJUST, true);
        let clearer = {
            let sync = Arc::clone(&sync);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(10));
                sync.set_flag(flag::WINDOW_ADJUST, false);
            })
        };
        sync.wait_flag(flag::WINDOW_ADJUST);
        assert!(!sync.get_flag(flag::WINDOW_ADJUST));
        clearer.join().expect("the clearing thread panicked");
    }

    #[test]
    fn an_unknown_flag_is_not_a_panic() {
        let sync = EngineSync::default();
        sync.set_flag(99, true);
        assert!(!sync.get_flag(99));
        sync.wait_flag(99);
    }

    #[test]
    fn a_message_holds_only_the_last_value_until_it_is_polled() {
        let sync = EngineSync::default();
        assert_eq!(sync.poll_size(size::WINDOW), None);
        sync.post_size(size::WINDOW, 640, 480);
        sync.post_size(size::WINDOW, 800, 600);
        // The two posts collapse into the second, and the poll empties it.
        assert_eq!(sync.poll_size(size::WINDOW), Some((800, 600)));
        assert_eq!(sync.poll_size(size::WINDOW), None);

        // The window's size and the drawable's are separate messages.
        sync.post_size(size::WINDOW, 640, 480);
        assert_eq!(sync.poll_size(size::DRAWABLE), None);
        assert_eq!(sync.poll_size(size::WINDOW), Some((640, 480)));
    }

    #[test]
    fn a_message_posted_from_another_thread_is_seen_once() {
        let sync = Arc::new(EngineSync::default());
        let poster = {
            let sync = Arc::clone(&sync);
            thread::spawn(move || sync.post_size(size::DRAWABLE, 1920, 1080))
        };
        poster.join().expect("the posting thread panicked");
        assert_eq!(sync.poll_size(size::DRAWABLE), Some((1920, 1080)));
        assert_eq!(sync.poll_size(size::DRAWABLE), None);
    }

    #[test]
    fn the_table_is_twelve_function_pointers() {
        // The header declares the same count, in the same order: two for the
        // run's handle, three per flag, five for the gates and two per message.
        assert_eq!(
            std::mem::size_of::<HostSync>(),
            12 * std::mem::size_of::<*const c_void>()
        );
    }

    #[test]
    fn a_null_handle_is_not_a_panic() {
        let null = std::ptr::null_mut();
        // SAFETY: every entry tolerates NULL, which is what a failed `create`
        // would leave in the engine's struct.
        unsafe {
            destroy(null);
            set_flag(null, flag::TERM, 1);
            assert_eq!(flag(null, flag::TERM), 0);
            wait_flag(null, flag::TERM);
            halt(null);
            resume(null);
            assert_eq!(main_sync_locked(null), 0);
            wait_main_sync(null);
            pass_secondary_sync(null);
            post_size(null, size::WINDOW, 1, 1);
            assert_eq!(
                poll_size(
                    null,
                    size::WINDOW,
                    std::ptr::null_mut(),
                    std::ptr::null_mut()
                ),
                0
            );
        }
    }

    #[test]
    fn the_table_round_trips_through_the_handles_it_hands_out() {
        let sync = HOST_SYNC;
        // SAFETY: the table's own entries, with handles they made.
        unsafe {
            let handle = (sync.create)();
            assert!(!handle.is_null());
            (sync.set_flag)(handle, flag::TERM_ACK, 1);
            assert_eq!((sync.flag)(handle, flag::TERM_ACK), 1);
            (sync.set_flag)(handle, flag::TERM_ACK, 0);
            assert_eq!((sync.flag)(handle, flag::TERM_ACK), 0);

            (sync.post_size)(handle, size::WINDOW, 320, 240);
            let (mut width, mut height) = (0, 0);
            assert_eq!(
                (sync.poll_size)(handle, size::WINDOW, &mut width, &mut height),
                1
            );
            assert_eq!((width, height), (320, 240));
            assert_eq!(
                (sync.poll_size)(handle, size::WINDOW, &mut width, &mut height),
                0
            );

            // Nothing was halted through the table: the RGSS thread reads
            // this before it reports, and no reporter is needed to read it.
            assert_eq!((sync.main_sync_locked)(handle), 0);
            (sync.destroy)(handle);
        }
    }
}
