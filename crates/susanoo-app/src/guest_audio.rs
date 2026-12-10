//! The native sound card for the WASI guest's 48 kHz mixer.
//!
//! The guest mixes BGM, BGS, ME and SE into interleaved stereo `f32` at a fixed
//! 48 kHz, on the thread that steps it (`susanoo_guest_audio`: Wasmtime's
//! `Game::mix`). A sound card pulls from a callback of its own, at its own
//! pace, and that callback must never wait for the game: a callback that blocks
//! on the stepping thread's lock glitches, and Android's AAudio treats a late
//! callback as an underrun. This module is the bounded hand-off between the
//! two:
//!
//! * the stepping host pushes what one guest step owes into a lock-free
//!   single-producer / single-consumer ring of [`BUFFER_FRAMES`] frames
//!   ([`Output::step`]);
//! * cpal's callback drains the ring and writes silence for whatever has not
//!   been written yet — it takes no lock, allocates nothing and never waits;
//! * a full ring drops the newest frames and counts them instead of growing,
//!   so a stalled device can neither grow the game's memory nor make its
//!   latency climb without bound.
//!
//! ## Pause
//!
//! A paused game gets silence *and* a queue that does not move: the callback
//! writes silence without popping, and [`Output::step`] pushes nothing (the
//! guest's mixer is not advanced either — the guest is not stepped under a
//! pause). Continuing plays on from exactly the sample where the listener
//! paused, which is what the native callback does by not calling the mixer
//! while paused.
//!
//! ## A new session
//!
//! [`Output::new_session`] clears the queue and the frame debt before a new
//! game, a loaded state or an F12 reset starts mixing, so the tail of the
//! previous one is never heard over the new one. [`Output::clear`] is the same
//! without resetting the health counters.
//!
//! ## The supply is the guest's frame rate
//!
//! The guest mixes on demand, so the sound it can supply is the sound its
//! steps ask for: one step owes `RATE / frame_rate()` frames (800 at 60 fps),
//! the same rule the libretro core uses (`audio_owed`). The ring absorbs the
//! jitter of a frame, not a game that runs slower than the frame rate it
//! reports — a game that is consistently 5 % slow will keep the queue near
//! empty and starve, and says so in the log.
//!
//! ## Integration
//!
//! The device opens once per process, before the first step, and is fed after
//! every step. Android's host must have bound the NDK context first
//! (`engine_jni::nativeCreate`), because cpal's AAudio backend needs it.
//!
//! ```no_run
//! use susanoo::guest_audio::Output;
//!
//! // Once, after the guest boots (the game's frame rate is known then).
//! let mut sound = Output::open(); // None: no device, or none at 48 kHz
//! if let Some(sound) = sound.as_mut() {
//!     sound.set_frame_rate(60.0);
//! }
//!
//! // Once per guest step, with the guest's own mix behind the closure:
//! if let Some(sound) = sound.as_mut() {
//!     sound.step(|out| {
//!         // The real host calls `game.mix(out)` here and fills silence if
//!         // that fails; the guest's mixer needs no lock of ours.
//!         out.fill(0.0);
//!     });
//! }
//!
//! // A new game, a restored state, F12: nothing of the old one is played.
//! if let Some(sound) = sound.as_mut() {
//!     sound.new_session();
//! }
//! ```
//!
//! The stream is not restarted by [`Output::new_session`]: the device belongs
//! to the process, the audio to the session. [`Output::stop`] closes the device
//! (the host halting the game), and [`Output::open`] makes a new [`Output`].

use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use susanoo_audio::source::CHANNELS;

use crate::host::log;

/// The rate the guest mixes at: `guest.rs`'s `SAMPLE_RATE`, the libretro
/// core's rate, and the one the native path asks for when a device will not
/// answer (`audio::OUTPUT_RATE`).
pub const RATE: u32 = 48_000;

/// How much mixed sound the ring can hold: about 85 ms at 48 kHz. Enough for
/// several game frames of scheduling jitter, small enough that a sound effect
/// is not heard late, and a hard bound on what a stalled device can queue.
const BUFFER_FRAMES: usize = 4096;

/// Frames per callback asked of the device when it accepts a size: about
/// 21 ms, the same request the native path makes.
const CALLBACK_FRAMES: u32 = 1024;

/// Frames one guest step mixes at a time. The guest's `mix` entry takes at
/// most 8192, and 1024 keeps one borrow of the module's memory short.
const STEP_FRAMES: usize = 1024;

/// Frames the callback converts at a time; the scratch for them is on the
/// callback's stack, so a callback never allocates.
const CHUNK_FRAMES: usize = 256;

/// The guest's frame rate before the host reports one.
const DEFAULT_FRAME_RATE: f64 = 60.0;

/// Whether this process already has a guest device open: a second one would
/// play over the first, so [`Output::open`] refuses instead.
static OPENED: AtomicBool = AtomicBool::new(false);

/* ---- the ring ----------------------------------------------------------- */

/// Interleaved stereo samples in flight between the stepping thread and the
/// device callback.
///
/// One producer (`push`: the thread that steps the guest) and one consumer
/// (`pop`: cpal's callback). The two counters are monotonic and wrapping; the
/// producer's `Release` store of `head` publishes the samples it wrote, the
/// consumer's `Acquire` load of it makes them readable, and `tail` works the
/// same way the other direction so the producer never overwrites a sample the
/// callback is still reading. Nothing here takes a lock, so the callback never
/// waits for the game.
///
/// `tail` is only ever moved by the consumer, which is what makes [`flush`]
/// safe from any thread: the producer only raises a flag, and the callback
/// throws the queue away on its next call.
///
/// [`flush`]: Ring::flush
struct Ring {
    slots: Box<[UnsafeCell<f32>]>,
    /// Samples produced in total (wrapping).
    head: AtomicUsize,
    /// Samples played in total (wrapping).
    tail: AtomicUsize,
    /// The consumer drops everything queued on its next `pop`.
    flush: AtomicBool,
    /// Samples the callback had to fill with silence (a health counter).
    starved: AtomicU64,
}

// SAFETY: `push` and `pop` touch disjoint slots at every moment — the producer
// only writes at or after `head`, the consumer only reads below `head` — and
// the atomics carry the ordering that makes the hand-off sound. `flush` is
// only read and acted on by the consumer.
unsafe impl Send for Ring {}
// SAFETY: as above; the two threads are the point of the type.
unsafe impl Sync for Ring {}

impl Ring {
    fn new(frames: usize) -> Self {
        Self {
            slots: (0..frames * CHANNELS)
                .map(|_| UnsafeCell::new(0.0))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            flush: AtomicBool::new(false),
            starved: AtomicU64::new(0),
        }
    }

    /// Writes what fits, answers how many samples were written (the rest is
    /// dropped: the device is behind and the queue must stay bounded).
    fn push(&self, samples: &[f32]) -> usize {
        let slots = self.slots.len();
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        let used = head.wrapping_sub(tail).min(slots);
        let written = samples.len().min(slots - used);
        for (offset, sample) in samples[..written].iter().enumerate() {
            let slot = head.wrapping_add(offset) % slots;
            // SAFETY: at most `slots` samples are in flight, so the `written`
            // slots from `head` on are not the consumer's; it only reads below
            // `head`, and `head` is published only after the loop.
            unsafe { *self.slots[slot].get() = *sample };
        }
        self.head
            .store(head.wrapping_add(written), Ordering::Release);
        written
    }

    /// Reads what is queued, answers how many samples were read.
    fn pop(&self, out: &mut [f32]) -> usize {
        self.apply_flush();
        let slots = self.slots.len();
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        let available = head.wrapping_sub(tail).min(slots);
        let read = out.len().min(available);
        for (offset, sample) in out[..read].iter_mut().enumerate() {
            let slot = tail.wrapping_add(offset) % slots;
            // SAFETY: `[tail, head)` was written by the producer before its
            // `Release` store of `head`, which the `Acquire` load above
            // synchronised with; the producer never writes below `head`.
            *sample = unsafe { *self.slots[slot].get() };
        }
        self.tail.store(tail.wrapping_add(read), Ordering::Release);
        read
    }

    /// Throws away everything queued, from any thread.
    fn flush(&self) {
        self.flush.store(true, Ordering::Release);
    }

    /// The consumer's side of [`flush`](Ring::flush).
    fn apply_flush(&self) {
        if self.flush.swap(false, Ordering::Acquire) {
            let head = self.head.load(Ordering::Acquire);
            self.tail.store(head, Ordering::Release);
        }
    }

    fn starve(&self, samples: usize) {
        self.starved.fetch_add(samples as u64, Ordering::Relaxed);
    }

    fn starved(&self) -> u64 {
        self.starved.load(Ordering::Relaxed)
    }

    fn reset_starved(&self) {
        self.starved.store(0, Ordering::Relaxed);
    }

    /// Frames waiting for the device: the tests' window into the hand-off.
    #[cfg(test)]
    fn queued(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail).min(self.slots.len()) / CHANNELS
    }
}

/* ---- the callback ------------------------------------------------------- */

/// Fills `out` (interleaved stereo samples) from the ring, silence where the
/// ring is empty, and counts the frames it had to invent. A paused game gets
/// silence and keeps the queue, so the resume continues at the sample the
/// pause stopped at.
fn drain(ring: &Ring, out: &mut [f32], paused: bool) {
    debug_assert!(out.len().is_multiple_of(CHANNELS));
    out.fill(0.0);
    if paused {
        return;
    }
    let read = ring.pop(out);
    ring.starve(out.len() - read);
}

/// One callback's worth of device samples: the mix, or silence where there is
/// none. `channels` is the device's channel count; the mix is stereo, so the
/// conversion is the native path's (`audio::map_frames`).
///
/// This is the whole realtime callback: no lock, no allocation, no wait. The
/// scratch it converts through is on this frame's stack.
fn fill<T: Copy>(
    ring: &Ring,
    out: &mut [T],
    channels: usize,
    paused: bool,
    silence: T,
    convert: impl Fn(f32) -> T,
) {
    // A partial frame at the end stays silent.
    out.fill(silence);
    let mut scratch = [0.0f32; CHUNK_FRAMES * CHANNELS];
    for device in out.chunks_mut(CHUNK_FRAMES * channels) {
        let frames = device.len() / channels;
        let stereo = &mut scratch[..frames * CHANNELS];
        drain(ring, stereo, paused);
        crate::audio::map_frames(stereo, device, channels, silence, &convert);
    }
}

/* ---- the device --------------------------------------------------------- */

/// Whether the device format is one this module converts from the stereo mix.
fn convertible(format: cpal::SampleFormat) -> bool {
    matches!(
        format,
        cpal::SampleFormat::F32
            | cpal::SampleFormat::I16
            | cpal::SampleFormat::U16
            | cpal::SampleFormat::I32
    )
}

/// The callback size to ask for: [`CALLBACK_FRAMES`] when the device accepts
/// it, its own default otherwise.
fn buffer_size(supported: &cpal::SupportedBufferSize) -> cpal::BufferSize {
    match supported {
        cpal::SupportedBufferSize::Range { min, max }
            if (*min..=*max).contains(&CALLBACK_FRAMES) =>
        {
            cpal::BufferSize::Fixed(CALLBACK_FRAMES)
        }
        _ => cpal::BufferSize::Default,
    }
}

/// How much a channel layout is preferred: stereo first, then mono (the mix is
/// averaged into it), then the rest (the mix takes the front pair).
fn channel_rank(channels: u16) -> u8 {
    match channels {
        2 => 0,
        1 => 1,
        _ => 2,
    }
}

/// How much a device format is preferred; the same order the native path tries.
fn format_rank(format: cpal::SampleFormat) -> u8 {
    match format {
        cpal::SampleFormat::F32 => 0,
        cpal::SampleFormat::I16 => 1,
        cpal::SampleFormat::U16 => 2,
        cpal::SampleFormat::I32 => 3,
        _ => u8::MAX,
    }
}

/// Asks the default device for a **48 kHz** output. The guest mixes at that
/// rate and nothing here resamples, so a device that cannot play it is an
/// error rather than a stream at a rate whose pitch is wrong.
fn negotiate(device: &cpal::Device) -> Result<(cpal::StreamConfig, cpal::SampleFormat), String> {
    // The device's own default first: it is the one the platform prefers.
    if let Ok(supported) = device.default_output_config()
        && supported.sample_rate() == RATE
        && convertible(supported.sample_format())
    {
        let config = cpal::StreamConfig {
            channels: supported.channels(),
            sample_rate: RATE,
            buffer_size: buffer_size(supported.buffer_size()),
        };
        return Ok((config, supported.sample_format()));
    }
    // Otherwise search the device's ranges for one that covers 48 kHz.
    // AAudio reports one range per rate, ALSA and PipeWire a continuous one.
    let ranges = device
        .supported_output_configs()
        .map_err(|err| format!("cannot query output configs: {err}"))?;
    let mut best: Option<(u8, u8, cpal::StreamConfig, cpal::SampleFormat)> = None;
    for range in ranges {
        if !convertible(range.sample_format())
            || range.min_sample_rate() > RATE
            || range.max_sample_rate() < RATE
        {
            continue;
        }
        let channels = range.channels();
        let chosen = (channel_rank(channels), format_rank(range.sample_format()));
        if best.as_ref().is_some_and(|best| (best.0, best.1) <= chosen) {
            continue;
        }
        let config = cpal::StreamConfig {
            channels,
            sample_rate: RATE,
            buffer_size: buffer_size(range.buffer_size()),
        };
        best = Some((chosen.0, chosen.1, config, range.sample_format()));
    }
    best.map(|(_, _, config, format)| (config, format))
        .ok_or_else(|| format!("the device cannot play {RATE} Hz"))
}

/// Builds the output stream for device samples of type `T`.
fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    ring: Arc<Ring>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32> + Send + 'static,
{
    let channels = usize::from(config.channels).max(1);
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
                fill(
                    &ring,
                    data,
                    channels,
                    crate::pause::paused(),
                    T::EQUILIBRIUM,
                    T::from_sample,
                );
            },
            |err| log(&format!("audio: guest output stream: {err}")),
            None,
        )
        .map_err(|err| err.to_string())
}

/// Opens and starts the default device at 48 kHz; answers the stream, its
/// channel count and its format.
fn open(ring: &Arc<Ring>) -> Result<(cpal::Stream, u16, cpal::SampleFormat), String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no audio output device")?;
    let (config, format) = negotiate(&device)?;
    let channels = config.channels;
    let stream = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, config, Arc::clone(ring)),
        cpal::SampleFormat::I16 => build::<i16>(&device, config, Arc::clone(ring)),
        cpal::SampleFormat::U16 => build::<u16>(&device, config, Arc::clone(ring)),
        cpal::SampleFormat::I32 => build::<i32>(&device, config, Arc::clone(ring)),
        other => Err(format!("unsupported sample format {other:?}")),
    }?;
    stream
        .play()
        .map_err(|err| format!("cannot start output: {err}"))?;
    Ok((stream, channels, format))
}

/* ---- the adapter -------------------------------------------------------- */

/// The voice of the WASI guest: a 48 kHz device draining a bounded ring that
/// the stepping host feeds.
///
/// One per process, like the device. See the module documentation for the
/// integration.
pub struct Output {
    /// The device; `None` once [`stop`](Output::stop) closed it.
    stream: Option<cpal::Stream>,
    /// What the device drains.
    ring: Arc<Ring>,
    /// Fractional frames the steps so far owe: a 60 fps step owes exactly 800,
    /// a 59.94 fps one carries the fraction to the next step.
    owed: f64,
    /// The guest's frame rate, frames a second.
    frame_rate: f64,
    /// One step's stereo samples, reused: no allocation per step.
    scratch: Vec<f32>,
    /// Frames the ring refused because the device is behind, since the last
    /// [`new_session`](Output::new_session).
    dropped: u64,
    /// The first starvation (and the first drop) has been logged.
    logged_starved: bool,
    logged_dropped: bool,
}

impl Output {
    /// Opens the default output device at [`RATE`] and starts the callback.
    ///
    /// `None` when there is no device, or none that plays 48 kHz: the game
    /// then runs silently, as the native path does without a sound card. The
    /// reason is logged.
    pub fn open() -> Option<Self> {
        if OPENED.swap(true, Ordering::SeqCst) {
            log("audio: guest output is already open");
            return None;
        }
        let ring = Arc::new(Ring::new(BUFFER_FRAMES));
        match open(&ring) {
            Ok((stream, channels, format)) => {
                log(&format!(
                    "audio: guest output at {RATE} Hz ({channels} channels, {format:?}, \
                     {BUFFER_FRAMES} frames buffered)"
                ));
                Some(Self {
                    stream: Some(stream),
                    ring,
                    owed: 0.0,
                    frame_rate: DEFAULT_FRAME_RATE,
                    scratch: vec![0.0; STEP_FRAMES * CHANNELS],
                    dropped: 0,
                    logged_starved: false,
                    logged_dropped: false,
                })
            }
            Err(error) => {
                log(&format!("audio: guest output: {error}"));
                OPENED.store(false, Ordering::SeqCst);
                None
            }
        }
    }

    /// The rate the device plays; always [`RATE`], because a device that
    /// cannot play it is not opened.
    pub fn rate(&self) -> u32 {
        RATE
    }

    /// Whether the device is open.
    pub fn running(&self) -> bool {
        self.stream.is_some()
    }

    /// The guest's frame rate (`Game::frame_rate`), which decides how many
    /// frames one step owes. A nonsensical value is ignored.
    pub fn set_frame_rate(&mut self, rate: f64) {
        if rate.is_finite() && rate >= 1.0 {
            self.frame_rate = rate.min(f64::from(RATE));
        }
    }

    /// Pushes the sound one guest step owes, asking `mix` for it.
    ///
    /// `mix` fills interleaved stereo `f32` samples at [`RATE`]; it is called
    /// once or twice per step, outside any lock of this module and with no
    /// other borrow held. It is called for the whole step even when the ring
    /// is full — the guest's mixer advances by the time the game has played, so
    /// `Audio.bgm_pos` stays with the game clock — and the frames that do not
    /// fit are dropped and counted. A paused game is not mixed at all: the
    /// guest is not stepped under the host's pause, and the queued sound waits
    /// for the resume.
    pub fn step(&mut self, mut mix: impl FnMut(&mut [f32])) {
        if crate::pause::paused() {
            // No debt across a pause: the resume starts at the pause point,
            // exactly as the native callback's mixer does not advance.
            self.owed = 0.0;
            self.note_health();
            return;
        }
        // A second of debt at most: a game that stalls must not mix a minute
        // of catch-up sound into a queue that can hold 85 ms of it.
        self.owed = (self.owed + f64::from(RATE) / self.frame_rate).min(f64::from(RATE));
        let whole = self.owed.floor();
        self.owed -= whole;
        let mut frames = whole as usize;
        while frames > 0 {
            let take = frames.min(STEP_FRAMES);
            let samples = &mut self.scratch[..take * CHANNELS];
            samples.fill(0.0);
            mix(samples);
            let pushed = self.ring.push(samples);
            self.dropped += ((samples.len() - pushed) / CHANNELS) as u64;
            frames -= take;
        }
        self.note_health();
    }

    /// Throws away the sound that has not been played yet: a new game, a
    /// loaded state, F12 — the next step starts a fresh queue.
    pub fn clear(&mut self) {
        self.ring.flush();
        self.owed = 0.0;
    }

    /// Starts from cleared state: what the previous session queued is dropped,
    /// the frame debt is forgotten and the health counters start over. The
    /// device stays open — it belongs to the process, the audio to the session.
    pub fn new_session(&mut self) {
        self.clear();
        self.dropped = 0;
        self.logged_starved = false;
        self.logged_dropped = false;
        self.ring.reset_starved();
    }

    /// Closes the device (the host halting the game). The queue is cleared; an
    /// [`open`](Output::open) makes a new adapter for the next game.
    pub fn stop(&mut self) {
        self.stream = None;
        OPENED.store(false, Ordering::SeqCst);
        self.clear();
    }

    /// Logs the first starvation and the first drop of a session: both mean
    /// the game is not feeding the device in real time, which is the one thing
    /// this adapter cannot fix for it.
    fn note_health(&mut self) {
        let starved = self.ring.starved();
        if !self.logged_starved && starved > 0 {
            self.logged_starved = true;
            log(&format!(
                "audio: guest output starved ({starved} frames of silence)"
            ));
        }
        if !self.logged_dropped && self.dropped > 0 {
            self.logged_dropped = true;
            log(&format!(
                "audio: guest output dropped {} frames (device behind)",
                self.dropped
            ));
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // Close the device before the slot is free again: `take` drops the
        // stream at the end of this statement.
        if self.stream.take().is_some() {
            OPENED.store(false, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use cpal::Sample;

    use super::*;

    /// An adapter with no device: the ring, the accounting and the callback's
    /// own functions are what the tests below drive.
    fn adapter() -> Output {
        Output {
            stream: None,
            ring: Arc::new(Ring::new(16)),
            owed: 0.0,
            frame_rate: DEFAULT_FRAME_RATE,
            scratch: vec![0.0; STEP_FRAMES * CHANNELS],
            dropped: 0,
            logged_starved: false,
            logged_dropped: false,
        }
    }

    /// Deterministic stereo frames, `frames` of them.
    fn tone(frames: usize) -> Vec<f32> {
        (0..frames * CHANNELS)
            .map(|sample| (sample % 97) as f32 / 97.0)
            .collect()
    }

    /// Runs one callback into an `f32` device with `channels` channels.
    fn callback(ring: &Ring, frames: usize, channels: usize, paused: bool) -> Vec<f32> {
        let mut out = vec![1.0; frames * channels];
        fill(ring, &mut out, channels, paused, 0.0, |sample| sample);
        out
    }

    #[test]
    fn the_ring_plays_what_it_was_given_and_wraps_around() {
        let ring = Ring::new(2);
        assert_eq!(ring.push(&[1.0, 2.0, 3.0, 4.0]), 4);
        let mut out = [0.0; 4];
        assert_eq!(ring.pop(&mut out), 4);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(ring.pop(&mut out), 0, "nothing is left");
        // The counters walked past the slots once: this write wraps.
        assert_eq!(ring.push(&[5.0, 6.0, 7.0, 8.0]), 4);
        assert_eq!(ring.pop(&mut out), 4);
        assert_eq!(out, [5.0, 6.0, 7.0, 8.0]);
    }

    #[test]
    fn a_full_ring_drops_the_newest_samples_instead_of_growing() {
        let ring = Ring::new(2);
        assert_eq!(ring.push(&[1.0; 6]), 4, "bounded to two frames");
        assert_eq!(ring.push(&[2.0; 2]), 0, "still full");
        let mut out = [0.0; 4];
        assert_eq!(ring.pop(&mut out), 4);
        assert_eq!(out, [1.0; 4], "what was queued first is what plays");
        assert_eq!(ring.push(&[3.0; 2]), 2, "room again after a pop");
    }

    #[test]
    fn a_flush_drops_the_queue_before_the_next_pop() {
        let ring = Ring::new(4);
        ring.push(&tone(3));
        ring.flush();
        // The producer may already have written the next session's samples;
        // a flush discards those too, and the queue then starts clean.
        assert_eq!(ring.push(&tone(2)), 2, "only the flushed frame is free");
        assert_eq!(ring.pop(&mut [0.0; 8]), 0);
        assert_eq!(ring.push(&tone(1)), 2);
        let mut out = [0.0; 2];
        assert_eq!(ring.pop(&mut out), 2, "the flush is done");
        assert_eq!(out, [tone(1)[0], tone(1)[1]]);
    }

    #[test]
    fn the_callback_gets_the_mix_and_silence_where_none_is_queued() {
        let ring = Ring::new(8);
        ring.push(&tone(2));
        let out = callback(&ring, 4, 2, false);
        assert_eq!(&out[..4], &tone(2)[..], "the queued frames play first");
        assert_eq!(&out[4..], &[0.0; 4], "the rest is silence");
        assert_eq!(ring.starved(), 4, "four samples (two frames) of silence");
    }

    #[test]
    fn a_paused_callback_is_silent_and_keeps_the_queue() {
        let ring = Ring::new(8);
        ring.push(&tone(2));
        assert_eq!(callback(&ring, 4, 2, true), [0.0; 8]);
        assert_eq!(ring.starved(), 0, "a pause is not a starvation");
        let out = callback(&ring, 2, 2, false);
        assert_eq!(
            out,
            &tone(2)[..],
            "the resume plays from the sample the pause stopped at"
        );
    }

    #[test]
    fn the_stereo_mix_reaches_every_device_layout() {
        // Mono: the average of the pair.
        let ring = Ring::new(4);
        ring.push(&[1.0, 0.0, 0.5, 0.5]);
        assert_eq!(callback(&ring, 2, 1, false), [0.5, 0.5]);

        // Four channels: the front pair, silence behind it.
        let ring = Ring::new(4);
        ring.push(&[1.0, -1.0, 0.25, -0.25]);
        assert_eq!(
            callback(&ring, 2, 4, false),
            [1.0, -1.0, 0.0, 0.0, 0.25, -0.25, 0.0, 0.0]
        );
    }

    #[test]
    fn an_i16_device_gets_the_converted_mix_and_silence() {
        let ring = Ring::new(4);
        ring.push(&[1.0, -1.0]);
        let mut out = [1i16; 4];
        fill(
            &ring,
            &mut out,
            2,
            false,
            i16::EQUILIBRIUM,
            i16::from_sample,
        );
        assert_eq!(out, [i16::MAX, i16::MIN, 0, 0]);
    }

    #[test]
    fn one_step_owes_its_share_of_the_rate() {
        let mut output = adapter();
        output.set_frame_rate(60.0);
        let mut frames = 0;
        output.step(|samples| frames += samples.len() / CHANNELS);
        assert_eq!(frames, 800, "48000 Hz / 60 fps");
        frames = 0;
        output.set_frame_rate(30.0);
        output.step(|samples| frames += samples.len() / CHANNELS);
        assert_eq!(frames, 1600);
    }

    #[test]
    fn a_fractional_frame_rate_carries_the_fraction() {
        let mut output = adapter();
        output.set_frame_rate(59.94);
        let mut total = 0;
        let mut counts = Vec::new();
        for _ in 0..100 {
            let mut frames = 0;
            output.step(|samples| frames += samples.len() / CHANNELS);
            counts.push(frames);
            total += frames;
        }
        // 100 steps of 59.94 fps are 100 * 48000 / 59.94 frames, carried
        // rather than truncated to 800.
        let exact = 100.0 * f64::from(RATE) / 59.94;
        assert!(
            (total as f64 - exact).abs() < 1.0,
            "{total} frames for {exact}"
        );
        assert!(counts.contains(&800) && counts.contains(&801), "{counts:?}");
    }

    #[test]
    fn a_stalled_game_owes_at_most_a_second_and_keeps_the_queue_bounded() {
        let mut output = adapter();
        output.set_frame_rate(1.0); // a step owes a whole second of sound
        let mut frames = 0;
        output.step(|samples| frames += samples.len() / CHANNELS);
        assert_eq!(frames, RATE as usize, "capped at a second");
        assert_eq!(output.dropped, (RATE as usize - 16) as u64, "16 frames fit");
        output.step(|samples| frames += samples.len() / CHANNELS);
        assert_eq!(
            frames,
            RATE as usize * 2,
            "the debt of a slow frame does not pile up"
        );
    }

    #[test]
    fn a_new_session_drops_the_previous_games_tail_but_keeps_playing() {
        let mut output = adapter();
        output.step(|samples| samples.fill(0.5));
        assert_eq!(callback(&output.ring, 16, 2, false), [0.5; 32]);

        // Something of the old game is still queued when the new one starts.
        output.step(|samples| samples.fill(0.5));
        assert_eq!(
            output.dropped,
            784 * 2,
            "the 16-frame ring overflowed twice"
        );
        output.new_session();
        assert_eq!(callback(&output.ring, 4, 2, false), [0.0; 8], "cleared");
        assert_eq!(output.dropped, 0, "the counters start over");
        assert_eq!(output.owed, 0.0);

        // The next session's steps are heard.
        output.step(|samples| samples.fill(-0.5));
        assert_eq!(callback(&output.ring, 4, 2, false), [-0.5; 8]);
    }

    /// A real device: the callback drains the queue at the device's pace.
    /// Ignored by default — it needs a sound card (the desktop host, not CI).
    ///
    /// The pause is not exercised here: under `cfg(test)` the pause flag is
    /// per thread (`pause`'s test flags) and the callback runs on cpal's
    /// thread, so this process cannot turn it for the callback.
    /// `a_paused_callback_is_silent_and_keeps_the_queue` covers that path.
    #[test]
    #[ignore = "needs the host's sound card"]
    fn a_real_device_drains_the_queue() {
        let Some(mut output) = Output::open() else {
            panic!("no audio output device on this host");
        };
        assert!(output.running());
        assert_eq!(output.rate(), RATE);
        output.set_frame_rate(60.0);
        // Two steps of silence: enough for the device to play, nothing audible.
        for _ in 0..2 {
            output.step(|samples| samples.fill(0.0));
        }
        assert!(output.ring.queued() > 0, "a step queued sound");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while output.ring.queued() > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(output.ring.queued(), 0, "the callback drained the queue");
        output.stop();
        assert!(!output.running());
    }

    #[test]
    fn a_paused_game_pushes_nothing_and_owes_nothing() {
        let _guard = crate::test_lock::the_shared_state();
        crate::pause::test_support::reset();
        let mut output = adapter();

        crate::pause::set_host_pause(true);
        let mut frames = 0;
        output.step(|samples| frames += samples.len() / CHANNELS);
        assert_eq!(frames, 0, "a paused game does not mix");
        assert_eq!(output.owed, 0.0, "and owes nothing across the pause");

        crate::pause::test_support::reset();
        output.step(|samples| frames += samples.len() / CHANNELS);
        assert_eq!(frames, 800, "the resume owes one ordinary step");
        crate::pause::test_support::reset();
    }
}
