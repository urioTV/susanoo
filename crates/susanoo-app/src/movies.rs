//! Movies for the engine (`Graphics.play_movie`), decoded by `susanoo-movie`.
//!
//! When the engine is built with `host_movie` it plays Ogg Theora through
//! these functions instead of theoraplay, libtheora and libvorbis (see
//! `MkxpzHostMovie` in the old host ABI). The interface follows theoraplay's,
//! which the engine's `Movie` was written against: a decoder thread fills a
//! queue of video frames (at most `max_frames` ahead) and audio packets, and
//! the engine takes them out with their presentation times.
//!
//! The decoder runs on its own thread with a large stack: the Theora decoder
//! needs more than the 1 MiB an Android thread gets by default.

use std::collections::VecDeque;
use std::ffi::c_int;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use susanoo_movie::Movie;

/// Stack for the decoder thread.
const DECODER_STACK: usize = 8 * 1024 * 1024;

/// A decoded frame as the engine reads it (`MkxpzMovieFrame`).
#[repr(C)]
pub struct Frame {
    pub playms: u32,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` RGBA bytes, owned by this frame.
    pub pixels: *mut u8,
    pixels_len: usize,
}

/// A decoded audio packet as the engine reads it (`MkxpzMovieAudio`).
#[repr(C)]
pub struct Audio {
    pub playms: u32,
    pub channels: c_int,
    pub freq: c_int,
    pub frames: c_int,
    /// `frames * channels` interleaved samples, owned by this packet.
    pub samples: *mut f32,
    samples_len: usize,
}

// SAFETY: the pointers are owned boxed slices, moved between threads whole.
unsafe impl Send for Frame {}
// SAFETY: as above.
unsafe impl Send for Audio {}

impl Frame {
    fn new(playms: u64, fps: f64, width: u32, height: u32, pixels: Vec<u8>) -> Box<Self> {
        let pixels = pixels.into_boxed_slice();
        let pixels_len = pixels.len();
        Box::new(Self {
            playms: u32::try_from(playms).unwrap_or(u32::MAX),
            fps,
            width,
            height,
            pixels: Box::into_raw(pixels).cast(),
            pixels_len,
        })
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: from `Box::into_raw` of a slice of `pixels_len` bytes.
        drop(unsafe {
            Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                self.pixels,
                self.pixels_len,
            ))
        });
    }
}

impl Audio {
    fn new(playms: u64, channels: u8, freq: u32, frames: usize, samples: Vec<f32>) -> Box<Self> {
        let samples = samples.into_boxed_slice();
        let samples_len = samples.len();
        Box::new(Self {
            playms: u32::try_from(playms).unwrap_or(u32::MAX),
            channels: c_int::from(channels),
            freq: c_int::try_from(freq).unwrap_or(0),
            frames: c_int::try_from(frames).unwrap_or(0),
            samples: Box::into_raw(samples).cast(),
            samples_len,
        })
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // SAFETY: from `Box::into_raw` of a slice of `samples_len` floats.
        drop(unsafe {
            Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                self.samples,
                self.samples_len,
            ))
        });
    }
}

/// What the decoder thread and the engine share.
#[derive(Default)]
struct Queues {
    initialized: bool,
    has_video: bool,
    has_audio: bool,
    video: VecDeque<Box<Frame>>,
    audio: VecDeque<Box<Audio>>,
    /// The decoder thread finished (end, error or stop).
    done: bool,
}

struct Shared {
    queues: Mutex<Queues>,
    /// Signalled when the engine takes a frame or asks to stop.
    room: Condvar,
    stop: AtomicBool,
}

/// One playing movie: the engine's handle.
pub struct Decoder {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Decoder {
    /// Starts decoding `bytes` on a new thread, keeping at most `max_frames`
    /// video frames ahead.
    pub fn start(bytes: Vec<u8>, max_frames: usize) -> Option<Self> {
        let shared = Arc::new(Shared {
            queues: Mutex::new(Queues::default()),
            room: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("movie-decoder".into())
            .stack_size(DECODER_STACK)
            .spawn(move || {
                let run = panic::catch_unwind(AssertUnwindSafe(|| {
                    decode(&worker, bytes, max_frames.max(1));
                }));
                if run.is_err() {
                    crate::host::log("movie: the decoder panicked");
                }
                let mut queues = worker.queues.lock().unwrap_or_else(|e| e.into_inner());
                queues.done = true;
            })
            .ok()?;
        Some(Self {
            shared,
            thread: Some(thread),
        })
    }

    fn queues(&self) -> std::sync::MutexGuard<'_, Queues> {
        self.shared.queues.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_initialized(&self) -> bool {
        self.queues().initialized
    }

    /// theoraplay's `isDecoding`: the thread runs or something is queued.
    pub fn is_decoding(&self) -> bool {
        let queues = self.queues();
        !queues.done || !queues.video.is_empty() || !queues.audio.is_empty()
    }

    pub fn has_video(&self) -> bool {
        self.queues().has_video
    }

    pub fn has_audio(&self) -> bool {
        self.queues().has_audio
    }

    pub fn available_video(&self) -> usize {
        self.queues().video.len()
    }

    pub fn take_video(&self) -> Option<Box<Frame>> {
        let frame = self.queues().video.pop_front();
        if frame.is_some() {
            self.shared.room.notify_all();
        }
        frame
    }

    pub fn take_audio(&self) -> Option<Box<Audio>> {
        self.queues().audio.pop_front()
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.room.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The decoder thread: video frames in order, with the audio up to each
/// frame's time decoded before it, as theoraplay interleaves them.
fn decode(shared: &Shared, bytes: Vec<u8>, max_frames: usize) {
    let mut movie = match Movie::open_bytes(bytes) {
        Ok(movie) => movie,
        Err(err) => {
            crate::host::log(&format!("movie: cannot open: {err}"));
            return;
        }
    };
    let info = movie.info();
    let fps = if info.fps_den == 0 {
        0.0
    } else {
        f64::from(info.fps_num) / f64::from(info.fps_den)
    };
    {
        let mut queues = shared.queues.lock().unwrap_or_else(|e| e.into_inner());
        queues.initialized = true;
        queues.has_video = info.has_video;
        queues.has_audio = info.has_audio;
    }

    let frame_bytes = info.width as usize * info.height as usize * 4;
    let mut audio_ms: u64 = 0;
    let mut audio_done = !info.has_audio;
    let mut video_done = !info.has_video;

    while !(video_done && audio_done) {
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        // The next video frame, once there is room for it.
        let mut frame_ms = u64::MAX;
        if !video_done {
            {
                let mut queues = shared.queues.lock().unwrap_or_else(|e| e.into_inner());
                while queues.video.len() >= max_frames && !shared.stop.load(Ordering::SeqCst) {
                    queues = shared.room.wait(queues).unwrap_or_else(|e| e.into_inner());
                }
            }
            if shared.stop.load(Ordering::SeqCst) {
                return;
            }
            let mut pixels = vec![0u8; frame_bytes];
            match movie.next_video_frame(&mut pixels) {
                Ok(Some(playms)) => {
                    frame_ms = playms;
                    let frame = Frame::new(playms, fps, info.width, info.height, pixels);
                    let mut queues = shared.queues.lock().unwrap_or_else(|e| e.into_inner());
                    queues.video.push_back(frame);
                }
                Ok(None) => video_done = true,
                Err(err) => {
                    crate::host::log(&format!("movie: video stopped: {err}"));
                    video_done = true;
                }
            }
        }
        // Audio up to the frame's time (all of it once the video ended).
        while !audio_done && (video_done || audio_ms <= frame_ms) {
            match movie.next_audio_packet() {
                Ok(Some(packet)) => {
                    audio_ms = packet.playms;
                    let audio = Audio::new(
                        packet.playms,
                        info.audio_channels,
                        info.audio_rate,
                        packet.frames,
                        packet.samples,
                    );
                    let mut queues = shared.queues.lock().unwrap_or_else(|e| e.into_inner());
                    queues.audio.push_back(audio);
                }
                Ok(None) => audio_done = true,
                Err(err) => {
                    crate::host::log(&format!("movie: audio stopped: {err}"));
                    audio_done = true;
                }
            }
            if shared.stop.load(Ordering::SeqCst) {
                return;
            }
        }
    }
}

/// `MkxpzHostMovie` from the old host ABI.
#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../susanoo-movie/tests/fixtures/clip.ogv"
        ))
        .expect("fixture")
    }

    #[test]
    fn a_movie_decodes_frames_in_order_with_its_soundtrack() {
        let decoder = Decoder::start(clip(), 30).expect("starts");
        while !decoder.is_initialized() {
            std::thread::yield_now();
        }
        assert!(decoder.has_video());
        assert!(decoder.has_audio());

        let (mut frames, mut audio_frames, mut last_ms) = (0, 0i64, -1i64);
        while decoder.is_decoding() {
            let mut took = false;
            if let Some(frame) = decoder.take_video() {
                assert_eq!((frame.width, frame.height), (160, 120));
                assert!((frame.fps - 10.0).abs() < 1e-9);
                assert!(i64::from(frame.playms) > last_ms, "frames in order");
                last_ms = i64::from(frame.playms);
                frames += 1;
                took = true;
            }
            if let Some(packet) = decoder.take_audio() {
                assert_eq!((packet.channels, packet.freq), (1, 44100));
                audio_frames += i64::from(packet.frames);
                took = true;
            }
            if !took {
                std::thread::yield_now();
            }
        }
        assert_eq!(frames, 30);
        assert!(
            (130_000..=134_000).contains(&audio_frames),
            "{audio_frames}"
        );
    }

    #[test]
    fn the_queue_never_runs_ahead_and_stop_ends_a_blocked_decoder() {
        let decoder = Decoder::start(clip(), 3).expect("starts");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(decoder.available_video() <= 3);
        drop(decoder); // joins although the decoder waits for room
    }

    #[test]
    fn rubbish_ends_decoding_instead_of_hanging() {
        let decoder = Decoder::start(b"not a movie".to_vec(), 30).expect("starts");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while decoder.is_decoding() {
            assert!(std::time::Instant::now() < deadline, "decoder hangs");
            std::thread::yield_now();
        }
        assert!(!decoder.is_initialized());
    }
}
