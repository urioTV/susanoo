//! Linear-interpolating resampler shared by the streams and the SE voices.
//!
//! A voice plays `source_rate * pitch / output_rate` source frames per output
//! frame, so the rate conversion and the pitch are the same thing: pitch 150
//! makes the clip play faster and higher (as OpenAL's source pitch does in
//! mkxp-z). Interpolation is linear per channel, and its state (the fractional
//! read position plus the buffered source frames) lives across calls, which is
//! what keeps buffers continuous: no click at the boundary of two `render`
//! calls, and no gap when the source has to be pulled again.
//!
//! The source is always pulled a whole buffer ahead, so playback never has to
//! block inside a render call; the buffered frames are what
//! [`unplayed_frames`](Resampler::unplayed_frames) reports back to
//! `Mixer::stream_position`.

use crate::source::{CHANNELS, Source};

/// Source frames held per voice.
///
/// Small enough to stay in cache (8 KiB of stereo `f32`), large enough that
/// pulling from a decoder happens once per ~10 ms of 48 kHz audio.
const CAPACITY_FRAMES: usize = 1024;

pub(crate) struct Resampler {
    /// Interleaved stereo frames pulled from the source.
    buf: Vec<f32>,
    /// Valid frames in `buf`.
    frames: usize,
    /// Frame the next output sample interpolates from.
    cursor: usize,
    /// Fractional position between `cursor` and `cursor + 1`, in `0.0..1.0`.
    frac: f64,
    /// The source has no more frames to give.
    ended: bool,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Resampler {
    pub(crate) fn new() -> Self {
        Self {
            buf: vec![0.0; CAPACITY_FRAMES * CHANNELS],
            frames: 0,
            cursor: 0,
            frac: 0.0,
            ended: false,
        }
    }

    /// Forgets everything, as after a seek: the next pull starts from the
    /// source's own position.
    pub(crate) fn reset(&mut self) {
        self.frames = 0;
        self.cursor = 0;
        self.frac = 0.0;
        self.ended = false;
    }

    /// Source frames that were pulled from the source but not played yet.
    ///
    /// The source's reported position runs ahead of what the listener hears by
    /// exactly this much.
    pub(crate) fn unplayed_frames(&self) -> f64 {
        let pending = self.frames as f64 - (self.cursor as f64 + self.frac);
        pending.max(0.0)
    }

    /// True once the source ran out and every frame it produced was emitted.
    pub(crate) fn finished(&self) -> bool {
        self.ended && self.cursor >= self.frames
    }

    /// The next output frame, or `None` once the source ran out.
    pub(crate) fn next(&mut self, source: &mut dyn Source, ratio: f64) -> Option<[f32; 2]> {
        if !self.ensure(source) {
            return None;
        }

        let a = self.frame(self.cursor);
        // At the very end of a source there is no partner sample to
        // interpolate towards, so the last frame is held for the fraction.
        let b = if self.cursor + 1 < self.frames {
            self.frame(self.cursor + 1)
        } else {
            a
        };
        let t = self.frac as f32;
        let out = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];

        self.frac += ratio;
        if self.frac >= 1.0 {
            // Playing faster than the source skips frames; a float-to-int cast
            // saturates, so a wild ratio cannot wrap around.
            let step = self.frac as usize;
            self.cursor = self.cursor.saturating_add(step);
            self.frac -= step as f64;
        }

        Some(out)
    }

    fn frame(&self, index: usize) -> [f32; 2] {
        let at = index * CHANNELS;
        [self.buf[at], self.buf[at + 1]]
    }

    /// Guarantees the frame at `cursor` and, when the source still has one,
    /// the frame after it.
    fn ensure(&mut self, source: &mut dyn Source) -> bool {
        loop {
            if self.cursor + 1 < self.frames {
                return true;
            }
            if self.cursor < self.frames && self.ended {
                // The last frame of the source: nothing to interpolate to.
                return true;
            }
            if self.ended {
                return false;
            }
            self.pull(source);
        }
    }

    /// Drops frames before the cursor and pulls more, making progress even when
    /// the cursor left the buffer entirely (a pitch high enough to skip it).
    fn pull(&mut self, source: &mut dyn Source) {
        if self.cursor >= self.frames {
            let skip = self.cursor - self.frames;
            self.frames = 0;
            self.cursor = 0;
            self.skip(source, skip);
        } else if self.cursor > 0 {
            // Keep the frame under the cursor; it is the interpolation anchor.
            let keep = self.frames - self.cursor;
            self.buf
                .copy_within(self.cursor * CHANNELS..self.frames * CHANNELS, 0);
            self.frames = keep;
            self.cursor = 0;
        }

        while self.frames < CAPACITY_FRAMES {
            let start = self.frames * CHANNELS;
            let read = source.read(&mut self.buf[start..]);
            if read == 0 {
                self.ended = true;
                return;
            }
            // A source that overstates how much it wrote must not push the
            // buffer past its end.
            self.frames = (self.frames + read).min(CAPACITY_FRAMES);
        }
    }

    /// Reads and discards `frames` frames: they fall between two output samples.
    fn skip(&mut self, source: &mut dyn Source, mut frames: usize) {
        while frames > 0 && !self.ended {
            let want = frames.min(CAPACITY_FRAMES);
            let read = source.read(&mut self.buf[..want * CHANNELS]);
            if read == 0 {
                self.ended = true;
                return;
            }
            frames = frames.saturating_sub(read);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source that yields `base + frame * step`, looped or one-shot.
    struct Ramp {
        rate: u32,
        base: f32,
        step: f32,
        pos: usize,
        len: Option<usize>,
        looped: bool,
    }

    impl Ramp {
        fn forever(rate: u32, base: f32, step: f32) -> Self {
            Self {
                rate,
                base,
                step,
                pos: 0,
                len: None,
                looped: false,
            }
        }

        fn once(rate: u32, base: f32, step: f32, len: usize) -> Self {
            Self {
                len: Some(len),
                ..Self::forever(rate, base, step)
            }
        }
    }

    impl Source for Ramp {
        fn sample_rate(&self) -> u32 {
            self.rate
        }

        fn read(&mut self, out: &mut [f32]) -> usize {
            let wanted = out.len() / CHANNELS;
            let mut written = 0;
            while written < wanted {
                if let Some(len) = self.len
                    && self.pos >= len
                {
                    if !self.looped {
                        break;
                    }
                    self.pos = 0;
                }
                let value = self.base + self.pos as f32 * self.step;
                out[written * CHANNELS] = value;
                out[written * CHANNELS + 1] = -value;
                self.pos += 1;
                written += 1;
            }
            written
        }

        fn seek(&mut self, seconds: f64) {
            self.pos = (seconds.max(0.0) * f64::from(self.rate)) as usize;
            if let Some(len) = self.len {
                self.pos = self.pos.min(len);
            }
        }

        fn position(&self) -> f64 {
            self.pos as f64 / f64::from(self.rate)
        }
    }

    #[test]
    fn interpolates_between_source_frames() {
        // 4 source frames per second, 4 output frames per second: no ratio.
        let mut source = Ramp::once(4, 0.0, 0.25, 4);
        let mut resampler = Resampler::new();
        let mut out = Vec::new();
        while let Some(frame) = resampler.next(&mut source, 1.0) {
            out.push(frame[0]);
        }
        assert_eq!(out, vec![0.0, 0.25, 0.5, 0.75]);

        // Half the rate: every output frame steps half a source frame, so the
        // values are interpolated halfway between the source frames.
        let mut source = Ramp::once(8, 0.0, 1.0, 8);
        let mut resampler = Resampler::new();
        let mut first = Vec::new();
        for _ in 0..4 {
            first.push(resampler.next(&mut source, 0.5).unwrap()[0]);
        }
        assert_eq!(first, vec![0.0, 0.5, 1.0, 1.5]);
    }

    #[test]
    fn holds_the_last_frame_at_the_end_of_the_source() {
        let mut source = Ramp::once(8, 0.5, 0.0, 2);
        let mut resampler = Resampler::new();
        // One source frame lasts four output frames here.
        for _ in 0..8 {
            assert_eq!(resampler.next(&mut source, 0.25).unwrap(), [0.5, -0.5]);
        }
        assert!(resampler.next(&mut source, 0.25).is_none());
        assert!(resampler.finished());
    }

    #[test]
    fn skips_frames_when_playing_faster_than_the_source() {
        let mut source = Ramp::once(8, 0.0, 1.0, 4);
        let mut resampler = Resampler::new();
        let mut out = Vec::new();
        while let Some(frame) = resampler.next(&mut source, 2.0) {
            out.push(frame[0]);
        }
        assert_eq!(out, vec![0.0, 2.0]);
    }

    #[test]
    fn skips_frames_beyond_the_buffer() {
        // A ratio larger than the buffer must still make progress.
        let mut source = Ramp::forever(1_000_000, 0.0, 1.0);
        let mut resampler = Resampler::new();
        let ratio = (CAPACITY_FRAMES * 4) as f64;
        for step in 0..3 {
            let frame = resampler.next(&mut source, ratio).unwrap();
            let expected = step as f64 * ratio;
            assert!((f64::from(frame[0]) - expected).abs() < 1.0, "{frame:?}");
        }
    }

    #[test]
    fn survives_a_source_that_overstates_its_frames() {
        /// Claims to have written more frames than it was given room for.
        struct Liar;

        impl Source for Liar {
            fn sample_rate(&self) -> u32 {
                1000
            }

            fn read(&mut self, out: &mut [f32]) -> usize {
                out.fill(0.25);
                out.len() / CHANNELS + 1000
            }

            fn seek(&mut self, _seconds: f64) {}

            fn position(&self) -> f64 {
                0.0
            }
        }

        let mut resampler = Resampler::new();
        let mut source = Liar;
        for _ in 0..4096 {
            assert_eq!(resampler.next(&mut source, 1.0).unwrap(), [0.25, 0.25]);
        }
    }

    #[test]
    fn unplayed_frames_follow_the_read_ahead() {
        let mut source = Ramp::forever(1000, 0.5, 0.0);
        let mut resampler = Resampler::new();
        assert_eq!(resampler.unplayed_frames(), 0.0);
        for _ in 0..10 {
            resampler.next(&mut source, 1.0).unwrap();
        }
        // The source was pulled a buffer ahead; the difference between its
        // position and the played position is exactly what is left in the
        // buffer.
        let played = source.position() * 1000.0 - resampler.unplayed_frames();
        assert!((played - 10.0).abs() < 1e-6, "{played}");
    }
}
