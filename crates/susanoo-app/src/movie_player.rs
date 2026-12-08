//! The movie player behind `Graphics.play_movie`.
//!
//! `movies.rs` decodes (a thread per movie, frames and audio packets queued);
//! this module is the player on top of it: waiting for the decoder, the
//! soundtrack's start and its feed to the mixer, the frame pacing with
//! catch-up skipping, and how far ahead audio may run. All of that lived in
//! `graphics.cpp`'s `Movie` struct; the engine now only opens the file, asks
//! what to do next and shows the pixels it gets.
//!
//! The pacing numbers are upstream's: frames ahead of playback in the decoder,
//! the 10 ms breath when nothing is ready, audio up to two seconds ahead in the
//! player and about a quarter of a second in the mixer.

use std::collections::VecDeque;
use std::ffi::c_int;
use std::panic::{self, AssertUnwindSafe};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::audio;
use crate::movies::{Audio, Decoder, Frame};

/// Frames the decoder may run ahead, as `DEF_MAX_VIDEO_FRAMES`.
pub const MAX_VIDEO_FRAMES: usize = 30;
/// How long to wait when nothing is ready, as `VIDEO_DELAY`.
pub const VIDEO_DELAY_MS: u64 = 10;
/// How far ahead of playback the player buffers audio, as
/// `AUDIO_BUFFER_LEN_MS`.
pub const AUDIO_LOOKAHEAD_MS: u32 = 2000;
/// What the mixer may hold ahead of playback, as `rate / 4`.
pub const AUDIO_AHEAD_DIVISOR: i32 = 4;

/// `MKXPZ_FILM_*`: what the engine should do this iteration.
pub const WAIT: i32 = 0;
pub const PRESENT: i32 = 1;
pub const END: i32 = 2;

/// `MkxpzMovieInfo`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Info {
    pub width: i32,
    pub height: i32,
    pub channels: i32,
    pub freq: i32,
    pub has_video: i32,
    pub has_audio: i32,
}

/// Milliseconds per frame at `fps`; 0 when the rate is unknown.
pub fn frame_ms(fps: f64) -> u32 {
    if fps == 0.0 { 0 } else { (1000.0 / fps) as u32 }
}

/// Whether a frame that should start at `play_ms` is behind by more than one
/// frame at `now_ms`, so later ones are dropped to catch up.
pub fn behind(now_ms: u32, play_ms: u32, frame_ms: u32) -> bool {
    frame_ms != 0 && now_ms.wrapping_sub(play_ms) >= frame_ms
}

/// Whether the player may still take audio packets: this one starts before
/// playback reaches `now + AUDIO_LOOKAHEAD_MS`.
pub fn audio_wants(play_ms: u32, now_ms: u32) -> bool {
    play_ms < now_ms.saturating_add(AUDIO_LOOKAHEAD_MS)
}

/// How many frames the mixer may hold ahead of playback at `rate` Hz.
pub fn audio_ahead(rate: i32) -> i32 {
    if rate <= 0 {
        0
    } else {
        rate / AUDIO_AHEAD_DIVISOR
    }
}

/// The packets waiting for the mixer, and the thread that feeds it.
struct Feed {
    queue: Arc<Mutex<VecDeque<Box<Audio>>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Feed {
    fn start(rate: i32, channels: i32, volume: i32) -> Self {
        audio::movie_start(rate, channels, volume);
        let queue: Arc<Mutex<VecDeque<Box<Audio>>>> = Arc::new(Mutex::new(VecDeque::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let incoming = Arc::clone(&queue);
        let quitting = Arc::clone(&stop);
        let ahead = audio_ahead(rate);
        let thread = std::thread::Builder::new()
            .name("movie-audio".into())
            .spawn(move || {
                while !quitting.load(Ordering::SeqCst) {
                    if audio::movie_queued() >= ahead {
                        std::thread::sleep(Duration::from_millis(VIDEO_DELAY_MS));
                        continue;
                    }
                    let item = incoming
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .pop_front();
                    match item {
                        Some(packet) => {
                            let channels = usize::try_from(packet.channels).unwrap_or(0);
                            let frames = usize::try_from(packet.frames).unwrap_or(0);
                            if channels > 0 && frames > 0 {
                                // SAFETY: the packet owns `frames * channels` samples.
                                let samples = unsafe {
                                    std::slice::from_raw_parts(
                                        packet.samples,
                                        frames.saturating_mul(channels),
                                    )
                                };
                                audio::movie_queue(samples, channels);
                            }
                        }
                        None => std::thread::sleep(Duration::from_millis(VIDEO_DELAY_MS)),
                    }
                }
            })
            .ok();
        Self {
            queue,
            stop,
            thread,
        }
    }

    fn push(&self, packet: Box<Audio>) {
        self.queue
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push_back(packet);
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.queue
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
        audio::movie_stop();
    }
}

/// One movie being played: the engine's handle.
pub struct Player {
    decoder: Decoder,
    video: Option<Box<Frame>>,
    audio: Option<Box<Audio>>,
    feed: Option<Feed>,
    started_audio: bool,
    volume: i32,
    info: Info,
}

impl Player {
    /// Opens a movie, starts its decoder and waits until it knows enough to
    /// play (upstream's `preparePlayback` followed by the first frame).
    pub fn open(bytes: Vec<u8>, volume: i32) -> Option<Self> {
        let decoder = Decoder::start(bytes, MAX_VIDEO_FRAMES)?;

        while !decoder.is_initialized() {
            if gave_up(&decoder) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(VIDEO_DELAY_MS));
        }

        let has_audio = decoder.has_audio();
        let has_video = decoder.has_video();
        if !has_video {
            return None;
        }

        /* The first audio packet, unless the decoder is already fully
         * buffered with video (then there is no audio to wait for yet). */
        let mut first_audio = None;
        if has_audio {
            while first_audio.is_none() {
                first_audio = decoder.take_audio();
                if first_audio.is_some() {
                    break;
                }
                if decoder.available_video() >= MAX_VIDEO_FRAMES {
                    break;
                }
                std::thread::sleep(Duration::from_millis(VIDEO_DELAY_MS));
            }
        }

        let video = loop {
            if let Some(frame) = decoder.take_video() {
                break frame;
            }
            if gave_up(&decoder) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(VIDEO_DELAY_MS));
        };

        let info = Info {
            width: i32::try_from(video.width).unwrap_or(0),
            height: i32::try_from(video.height).unwrap_or(0),
            channels: first_audio.as_ref().map_or(0, |audio| audio.channels),
            freq: first_audio.as_ref().map_or(0, |audio| audio.freq),
            has_video: 1,
            has_audio: i32::from(has_audio),
        };

        let mut player = Self {
            decoder,
            video: Some(video),
            audio: first_audio,
            feed: None,
            started_audio: false,
            volume,
            info,
        };
        /* With audio, open the soundtrack at once: `startAudio` queued the
         * packet it had and buffered the rest from time 0. */
        if player.audio.is_some() && player.info.has_audio != 0 {
            player.start_audio(volume);
        }
        Some(player)
    }

    /// What the engine reads for its video bitmap.
    pub fn info(&self) -> Info {
        self.info
    }

    fn start_audio(&mut self, volume: i32) {
        let (channels, rate) = match self.audio.as_ref() {
            Some(audio) => (audio.channels, audio.freq),
            None => (0, 0),
        };
        let rate = if rate > 0 { rate } else { 44_100 };
        let feed = Feed::start(rate, channels, volume);
        if let Some(packet) = self.audio.take() {
            feed.push(packet);
        }
        self.feed = Some(feed);
        self.started_audio = true;
        self.buffer_audio(0);
    }

    /// Decoder → mixer, up to the lookahead.
    fn buffer_audio(&mut self, now_ms: u32) {
        let Some(feed) = self.feed.as_ref() else {
            return;
        };
        while let Some(packet) = self.decoder.take_audio() {
            let play_ms = packet.playms;
            feed.push(packet);
            if !audio_wants(play_ms, now_ms) {
                break;
            }
        }
    }

    /// One iteration of the playback loop: what the engine should do now.
    pub fn next(&mut self, now_ms: u32) -> Step {
        if !self.decoder.is_decoding() {
            return Step::End;
        }

        if self.video.is_none() {
            self.video = self.decoder.take_video();
        }

        if self.info.has_audio != 0 {
            if self.audio.is_none() {
                self.audio = self.decoder.take_audio();
            }
            if self.audio.is_some() && !self.started_audio {
                let volume = self.volume;
                self.start_audio(volume);
            }
        }

        let mut present = None;
        if let Some(video) = self.video.as_ref()
            && video.playms <= now_ms
        {
            let limit = frame_ms(video.fps);
            let mut last = self.video.take().expect("just checked");
            if behind(now_ms, last.playms, limit) {
                /* Drop frames until one is current. */
                while let Some(next) = self.decoder.take_video() {
                    last = next;
                    if !behind(now_ms, last.playms, limit) {
                        break;
                    }
                }
            }
            present = Some(last);
        }

        if let Some(video) = present {
            if self.started_audio {
                self.buffer_audio(now_ms);
            }
            self.video = Some(video);
            let frame = self.video.as_ref().expect("just set");
            return Step::Present {
                pixels: frame.pixels.cast_const(),
                width: i32::try_from(frame.width).unwrap_or(0),
                height: i32::try_from(frame.height).unwrap_or(0),
            };
        }

        if self.started_audio {
            self.buffer_audio(now_ms);
        }
        Step::Wait
    }
}

/// What the loop should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Present {
        pixels: *const u8,
        width: i32,
        height: i32,
    },
    Wait,
    End,
}

/// Whether the decoder gave up: it stopped decoding before playback started.
fn gave_up(decoder: &Decoder) -> bool {
    !decoder.is_decoding()
}

/* ---- the engine's side ------------------------------------------------- */

/// `MkxpzHostFilm` from the old host ABI (`MkxpzMovieInfo` is [`Info`]).
#[repr(C)]
pub struct HostFilm {
    open: unsafe extern "C" fn(*const u8, usize, c_int, *mut Info) -> *mut Player,
    next: unsafe extern "C" fn(*mut Player, u32, *mut *const u8, *mut i32, *mut i32) -> c_int,
    layout: unsafe extern "C" fn(i32, i32, i32, i32, *mut f64, *mut f64, *mut f64),
    close: unsafe extern "C" fn(*mut Player),
}

/// The table handed to the engine.
pub const HOST_FILM: HostFilm = HostFilm {
    open: open_entry,
    next: next_entry,
    layout: layout_entry,
    close: close_entry,
};

/// Where a movie's picture goes on a screen: the scale that fits it and the
/// centred origin, as `Graphics.playMovie` computed it.
pub fn layout(screen: (i32, i32), film: (i32, i32)) -> Layout {
    let (screen_w, screen_h) = (f64::from(screen.0), f64::from(screen.1));
    let (film_w, film_h) = (f64::from(film.0), f64::from(film.1));
    if film_w <= 0.0 || film_h <= 0.0 {
        return Layout {
            ratio: 1.0,
            x: 0.0,
            y: 0.0,
        };
    }
    let ratio = (screen_w / film_w).min(screen_h / film_h);
    Layout {
        ratio,
        x: screen_w / 2.0 - film_w * ratio / 2.0,
        y: screen_h / 2.0 - film_h * ratio / 2.0,
    }
}

/// The scale and origin a movie is drawn at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub ratio: f64,
    pub x: f64,
    pub y: f64,
}

unsafe extern "C" fn layout_entry(
    screen_w: i32,
    screen_h: i32,
    film_w: i32,
    film_h: i32,
    ratio: *mut f64,
    x: *mut f64,
    y: *mut f64,
) {
    let placed = layout((screen_w, screen_h), (film_w, film_h));
    // SAFETY: the caller passes writable out-parameters or null.
    unsafe {
        if !ratio.is_null() {
            *ratio = placed.ratio;
        }
        if !x.is_null() {
            *x = placed.x;
        }
        if !y.is_null() {
            *y = placed.y;
        }
    }
}

/// Opens a movie for the engine, remembering the volume for a soundtrack that
/// starts later.
///
/// # Safety
/// `data` must point to `size` readable bytes; `info` must be writable.
unsafe extern "C" fn open_entry(
    data: *const u8,
    size: usize,
    volume: c_int,
    info: *mut Info,
) -> *mut Player {
    let opened = panic::catch_unwind(AssertUnwindSafe(|| {
        if data.is_null() || size == 0 {
            return ptr::null_mut();
        }
        /* SAFETY: the caller passes `size` readable bytes (see above). */
        let bytes = unsafe { std::slice::from_raw_parts(data, size) }.to_vec();
        match Player::open(bytes, volume) {
            Some(player) => {
                if !info.is_null() {
                    /* SAFETY: the caller passes a writable struct (see above). */
                    unsafe { *info = player.info() };
                }
                Box::into_raw(Box::new(player))
            }
            None => ptr::null_mut(),
        }
    }));
    opened.unwrap_or(ptr::null_mut())
}

/// The next action: `MKXPZ_FILM_WAIT`, `PRESENT` with the pixels at `*pixels`,
/// or `END`.
///
/// # Safety
/// `player` must be a handle from `open_entry`; the out-parameters must be
/// writable or null.
unsafe extern "C" fn next_entry(
    player: *mut Player,
    now_ms: u32,
    pixels: *mut *const u8,
    width: *mut i32,
    height: *mut i32,
) -> c_int {
    if player.is_null() {
        return END;
    }
    let step = panic::catch_unwind(AssertUnwindSafe(|| {
        /* SAFETY: the caller passes a live handle (see above). */
        unsafe { &mut *player }.next(now_ms)
    }));
    match step {
        Ok(Step::Present {
            pixels: data,
            width: w,
            height: h,
        }) => {
            // SAFETY: the caller passes writable out-parameters or null.
            unsafe {
                if !pixels.is_null() {
                    *pixels = data;
                }
                if !width.is_null() {
                    *width = w;
                }
                if !height.is_null() {
                    *height = h;
                }
            }
            PRESENT
        }
        Ok(Step::Wait) => WAIT,
        Ok(Step::End) => END,
        Err(_) => {
            crate::host::log("movie: the player panicked");
            END
        }
    }
}

/// # Safety
/// `player` must be a handle from `open_entry` that is closed once.
unsafe extern "C" fn close_entry(player: *mut Player) {
    if player.is_null() {
        return;
    }
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the engine closes each handle once (see above).
        drop(unsafe { Box::from_raw(player) });
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_time_follows_the_rate() {
        assert_eq!(frame_ms(25.0), 40);
        assert_eq!(frame_ms(0.0), 0);
        assert_eq!(frame_ms(60.0), 16);
    }

    #[test]
    fn a_frame_is_dropped_only_when_it_is_a_whole_frame_late() {
        assert!(!behind(100, 100, 40));
        assert!(!behind(139, 100, 40));
        assert!(behind(140, 100, 40));
        // An unknown rate never catches up.
        assert!(!behind(10_000, 0, 0));
        // The subtraction wraps, as the engine's Uint32 milliseconds do: a
        // frame at 2^32 - 10 ms is 60 ms behind at 50 ms.
        assert!(behind(50, 4_294_967_286, 40));
        assert!(!behind(10, 4_294_967_290, 40));
    }

    #[test]
    fn audio_may_run_two_seconds_ahead() {
        assert!(audio_wants(1_000, 500));
        assert!(audio_wants(2_499, 500));
        assert!(!audio_wants(2_500, 500));
    }

    #[test]
    fn a_movie_is_scaled_to_fit_and_centred() {
        // A 4:3 film in a 640x480 screen fills it exactly.
        let fitted = layout((640, 480), (320, 240));
        assert_eq!(fitted.ratio, 2.0);
        assert_eq!((fitted.x, fitted.y), (0.0, 0.0));
        // A wide film in a tall screen is scaled by its width and centred.
        let wide = layout((640, 480), (640, 160));
        assert_eq!(wide.ratio, 1.0);
        assert_eq!((wide.x, wide.y), (0.0, 160.0));
        // A film bigger than the screen shrinks.
        let big = layout((640, 480), (1280, 960));
        assert_eq!(big.ratio, 0.5);
        // A broken size does not divide by zero.
        let broken = layout((640, 480), (0, 0));
        assert_eq!(broken.ratio, 1.0);
    }

    #[test]
    fn the_mixer_may_hold_a_quarter_second() {
        assert_eq!(audio_ahead(44_100), 11_025);
        assert_eq!(audio_ahead(48_000), 12_000);
        assert_eq!(audio_ahead(0), 0);
        assert_eq!(audio_ahead(-5), 0);
    }
}
