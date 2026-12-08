//! The contract between decoders and the mixer.

use std::sync::Arc;

/// Every source yields interleaved stereo: `[left, right, left, right, ...]`.
pub const CHANNELS: usize = 2;

/// A stream of audio frames at the source's own sample rate.
///
/// Mono files are duplicated to both channels, multi-channel files are
/// folded down to stereo by the decoder. Samples are in `-1.0..=1.0`.
///
/// Whether a source loops is decided when it is opened: a looping source
/// never ends (it wraps to its loop start), a one-shot source ends once.
pub trait Source: Send {
    /// Frames per second of what [`read`](Self::read) yields.
    fn sample_rate(&self) -> u32;

    /// Fills `out` (interleaved stereo, so `out.len() / 2` frames) and
    /// returns the number of frames written. Fewer than requested means the
    /// source has ended; a looping source always fills `out` completely.
    fn read(&mut self, out: &mut [f32]) -> usize;

    /// Moves to `seconds` from the start of the file, clamped to its length.
    fn seek(&mut self, seconds: f64);

    /// Current position in seconds from the start of the file (after a loop
    /// wrapped, the position inside the file, not the time played).
    fn position(&self) -> f64;
}

/// A fully decoded clip, shared between every voice that plays it (SE).
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    /// Frames per second.
    pub rate: u32,
    /// Interleaved stereo samples.
    pub samples: Vec<f32>,
}

impl Pcm {
    /// Number of frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / CHANNELS
    }

    /// Size in memory, for cache budgets.
    pub fn bytes(&self) -> usize {
        self.samples.len() * std::mem::size_of::<f32>()
    }
}

/// Plays a [`Pcm`] once.
#[derive(Debug, Clone)]
pub struct PcmSource {
    pcm: Arc<Pcm>,
    /// Next frame to read.
    frame: usize,
}

impl PcmSource {
    pub fn new(pcm: Arc<Pcm>) -> Self {
        Self { pcm, frame: 0 }
    }
}

impl Source for PcmSource {
    fn sample_rate(&self) -> u32 {
        self.pcm.rate
    }

    fn read(&mut self, out: &mut [f32]) -> usize {
        let wanted = out.len() / CHANNELS;
        let left = self.pcm.frames().saturating_sub(self.frame);
        let frames = wanted.min(left);
        let start = self.frame * CHANNELS;
        let end = start + frames * CHANNELS;
        out[..frames * CHANNELS].copy_from_slice(&self.pcm.samples[start..end]);
        self.frame += frames;
        frames
    }

    fn seek(&mut self, seconds: f64) {
        let frame = (seconds.max(0.0) * f64::from(self.pcm.rate)) as usize;
        self.frame = frame.min(self.pcm.frames());
    }

    fn position(&self) -> f64 {
        if self.pcm.rate == 0 {
            return 0.0;
        }
        self.frame as f64 / f64::from(self.pcm.rate)
    }
}

/// Audio pushed while it plays, e.g. a movie's soundtrack decoded frame by
/// frame on another thread.
///
/// [`Feed::new`] returns the producer handle and the [`FeedSource`] the mixer
/// plays. Running dry is silence, not the end: the source ends only once the
/// producer has [closed](Feed::close) it and everything queued was played.
#[derive(Debug, Clone)]
pub struct Feed {
    state: Arc<std::sync::Mutex<FeedState>>,
}

#[derive(Debug, Default)]
struct FeedState {
    /// Interleaved stereo samples not played yet.
    samples: std::collections::VecDeque<f32>,
    closed: bool,
    /// Frames handed to the mixer so far.
    played: u64,
}

/// The playing end of a [`Feed`].
#[derive(Debug)]
pub struct FeedSource {
    state: Arc<std::sync::Mutex<FeedState>>,
    rate: u32,
}

impl Feed {
    /// A feed of frames at `rate`.
    pub fn new(rate: u32) -> (Self, FeedSource) {
        let state = Arc::new(std::sync::Mutex::new(FeedState::default()));
        (
            Self {
                state: Arc::clone(&state),
            },
            FeedSource {
                state,
                rate: rate.max(1),
            },
        )
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Queues interleaved stereo samples (an odd trailing sample is dropped).
    pub fn push(&self, samples: &[f32]) {
        let whole = samples.len() / CHANNELS * CHANNELS;
        self.state().samples.extend(&samples[..whole]);
    }

    /// Frames queued and not played yet.
    pub fn queued_frames(&self) -> usize {
        self.state().samples.len() / CHANNELS
    }

    /// No more audio will come; the source ends once the queue drains.
    pub fn close(&self) {
        self.state().closed = true;
    }
}

impl FeedSource {
    fn state(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

impl Source for FeedSource {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn read(&mut self, out: &mut [f32]) -> usize {
        let wanted = out.len() / CHANNELS;
        let mut state = self.state();
        let available = state.samples.len() / CHANNELS;
        let frames = wanted.min(available);
        for (slot, sample) in out.iter_mut().zip(state.samples.drain(..frames * CHANNELS)) {
            *slot = sample;
        }
        state.played += frames as u64;
        if frames == wanted || state.closed {
            return frames;
        }
        // Running dry while the producer is still at work: silence.
        out[frames * CHANNELS..wanted * CHANNELS].fill(0.0);
        wanted
    }

    fn seek(&mut self, _seconds: f64) {
        // Pushed audio has no seekable past.
    }

    fn position(&self) -> f64 {
        self.state().played as f64 / f64::from(self.rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(frames: usize) -> Arc<Pcm> {
        let samples = (0..frames)
            .flat_map(|i| {
                let value = i as f32 / frames as f32;
                [value, -value]
            })
            .collect();
        Arc::new(Pcm { rate: 10, samples })
    }

    #[test]
    fn pcm_source_plays_once_and_ends() {
        let mut source = PcmSource::new(ramp(5));
        let mut out = [0.0; 8];
        assert_eq!(source.read(&mut out), 4);
        assert_eq!(&out[..2], &[0.0, -0.0]);
        assert_eq!(source.read(&mut out), 1);
        assert_eq!(source.read(&mut out), 0);
    }

    #[test]
    fn feed_plays_what_was_pushed_then_silence_until_closed() {
        let (feed, mut source) = Feed::new(10);
        feed.push(&[0.5, -0.5, 0.25, -0.25]);
        assert_eq!(feed.queued_frames(), 2);

        let mut out = [9.0; 6];
        assert_eq!(
            source.read(&mut out),
            3,
            "a dry feed is silence, not the end"
        );
        assert_eq!(out, [0.5, -0.5, 0.25, -0.25, 0.0, 0.0]);
        assert_eq!(feed.queued_frames(), 0);

        feed.push(&[0.1, 0.1]);
        feed.close();
        assert_eq!(source.read(&mut out), 1, "closed: the rest, then the end");
        assert_eq!(source.read(&mut out), 0);
        assert!((source.position() - 0.3).abs() < 1e-9);
    }

    #[test]
    fn pcm_source_seeks_in_seconds() {
        let mut source = PcmSource::new(ramp(20));
        source.seek(1.0);
        assert!((source.position() - 1.0).abs() < 1e-9);
        source.seek(99.0);
        assert!((source.position() - 2.0).abs() < 1e-9);
        let mut out = [0.0; 4];
        assert_eq!(source.read(&mut out), 0);
    }
}
