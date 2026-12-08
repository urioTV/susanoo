//! RGSS mixing semantics: BGM tracks, BGS, ME and a pool of SE voices.
//!
//! This replaces mkxp-z's OpenAL stack (`audio.cpp`, `audiostream.cpp`,
//! `soundemitter.cpp`, `alstream.cpp`) with a mixer that the host drives from
//! its audio callback. The mapping is one to one:
//!
//! * a [`Mixer`] owns the BGM tracks, one BGS stream, one ME stream and the SE
//!   voices; nothing is locked, the caller owns the instance;
//! * `Audio.bgm_play` is [`Mixer::prepare_stream`] followed by
//!   [`Mixer::start_stream`], because decoding a file must happen outside the
//!   lock the engine holds around the mixer;
//! * `Audio.bgm_fade` / `bgs_fade` / `me_fade` are [`Mixer::fade_stream`];
//! * the ME watch thread of mkxp-z is folded into [`Mixer::render`]: the ME
//!   ducks the BGM (out over 200 ms, back in over 1000 ms) while the ME plays;
//! * `SoundEmitter` is [`Mixer::play_se`] with its voice-stealing order.
//!
//! ## Timing
//!
//! mkxp-z runs its fades in threads that sleep between steps (`AUDIO_SLEEP`),
//! and the ME watch is a thread of its own. Here every fade and every ducking
//! transition advances by rendered output frames, so a given sequence of calls
//! always produces the same samples, independent of the host's buffer size;
//! that is also what makes the tests of this module deterministic. A ramp has
//! the same shape in both implementations, mkxp-z quantises it to ~10 ms steps.
//!
//! ## Gain
//!
//! Each stream's gain is
//! `base × fade-out × fade-in × external (ME ducking) × group`,
//! exactly mkxp-z's multiplicative `VolumeType` set; `base` and the pitch are
//! linear like an OpenAL gain (`volume / 100`, `pitch / 100`). The ME never
//! ducks the BGS, and the SE voices are unaffected by everything but their own
//! volume and the effects group.

use std::sync::Arc;

use crate::source::{CHANNELS, Pcm, PcmSource, Source};

mod resample;

use resample::Resampler;

/// Fade-in applied when a stream is started at a position, in milliseconds
/// (`AudioStream::startFadeIn`, which always takes one second).
const FADE_IN_MS: u32 = 1000;

/// How long the BGM takes to duck out under an ME, in milliseconds
/// (`meWatchFun`, `fadeOutStep = 1 / (200 / AUDIO_SLEEP)`).
const ME_FADE_OUT_MS: u32 = 200;

/// How long the BGM takes to come back after an ME, in milliseconds.
const ME_FADE_IN_MS: u32 = 1000;

/// Sizes of the mixer's streams and voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerConfig {
    /// Number of BGM tracks (RGSS3 lets a script pick one). At least one.
    pub bgm_tracks: usize,
    /// Number of SE voices; playing more sounds at once steals voices.
    pub se_voices: usize,
}

impl Default for MixerConfig {
    fn default() -> Self {
        Self {
            bgm_tracks: 1,
            se_voices: 6,
        }
    }
}

/// One of the streams RGSS can play.
///
/// `Bgm(usize)` selects a BGM track; out-of-range indices are ignored (see
/// [`Mixer::prepare_stream`]) instead of panicking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// A BGM track; the ME ducks every track.
    Bgm(usize),
    /// Background sound, never ducked.
    Bgs,
    /// Music effect: plays once and ducks the BGM while it lasts.
    Me,
    /// A movie's soundtrack (`Graphics.play_movie`), usually a
    /// [`Feed`](crate::source::Feed); plays once, never ducked.
    Movie,
}

/// What [`Mixer::prepare_stream`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayPlan {
    /// Same clip, volume and pitch, still running: nothing to do.
    Unchanged,
    /// Same clip and pitch, other volume: the base volume was updated.
    VolumeUpdated,
    /// A new source has to be decoded and handed to
    /// [`Mixer::start_stream`].
    NeedsSource,
}

/// Volume groups the player can turn down in settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// BGM, BGS and ME.
    Music,
    /// SE voices.
    Effects,
}

/// The mixer: BGM tracks, BGS, ME and the SE voices.
///
/// Not internally locked: the engine keeps the instance in the audio thread's
/// state, or behind its own lock while it decodes a file between
/// [`prepare_stream`](Mixer::prepare_stream) and
/// [`start_stream`](Mixer::start_stream).
pub struct Mixer {
    output_rate: u32,
    bgm: Vec<Track>,
    bgs: Track,
    me: Track,
    movie: Track,
    voices: Vec<Voice>,
    /// Voice indices, lowest priority first (`SoundEmitter::srcPrio`).
    se_order: Vec<usize>,
    music_gain: f32,
    effects_gain: f32,
    duck: Duck,
}

impl Mixer {
    /// Creates a mixer that renders at `output_rate` frames per second.
    ///
    /// A rate of zero or empty track/voice counts are clamped to one rather
    /// than producing a mixer that divides by zero or an SE pool in which
    /// `play_se` has no voice to choose.
    pub fn new(output_rate: u32, config: MixerConfig) -> Self {
        let output_rate = output_rate.max(1);
        let bgm_tracks = config.bgm_tracks.max(1);
        let se_voices = config.se_voices.max(1);

        Self {
            output_rate,
            bgm: (0..bgm_tracks).map(|_| Track::new()).collect(),
            bgs: Track::new(),
            me: Track::new(),
            movie: Track::new(),
            voices: (0..se_voices).map(|_| Voice::default()).collect(),
            se_order: (0..se_voices).collect(),
            music_gain: 1.0,
            effects_gain: 1.0,
            duck: Duck::NotPlaying,
        }
    }

    /// Step one of `Audio.xxx_play`: decides whether the caller has to decode
    /// a source, and applies a volume-only change in place.
    ///
    /// An out-of-range [`Stream::Bgm`] index is ignored: it reports
    /// [`PlayPlan::Unchanged`] and every other call on it is a no-op, so a
    /// script mistake cannot stop or hijack another track's music. (mkxp-z
    /// raises an exception from `getTrackByIndex`, which the RGSS binding
    /// turns into a script error; the mixer has no way to report one.)
    pub fn prepare_stream(
        &mut self,
        stream: Stream,
        key: &str,
        volume: i32,
        pitch: i32,
    ) -> PlayPlan {
        let volume = clamp_volume(volume);
        let pitch = clamp_pitch(pitch);
        match self.track_mut(stream) {
            Some(track) => track.prepare(key, volume, pitch),
            None => PlayPlan::Unchanged,
        }
    }

    /// Step two of `Audio.xxx_play`, called when
    /// [`prepare_stream`](Self::prepare_stream) asked for a source.
    ///
    /// Cancels running fades, replaces the source, applies volume and pitch and
    /// either plays, or (for a BGM the ME has paused) waits until the ME ends.
    /// A `position` greater than zero seeks there and starts a one second
    /// fade-in. Out-of-range BGM tracks are ignored.
    pub fn start_stream(
        &mut self,
        stream: Stream,
        key: &str,
        source: Box<dyn Source>,
        volume: i32,
        pitch: i32,
        position: f64,
    ) {
        let volume = clamp_volume(volume);
        let pitch = clamp_pitch(pitch);
        let output_rate = self.output_rate;
        if let Some(track) = self.track_mut(stream) {
            track.start(key, source, volume, pitch, position, output_rate);
        }
    }

    /// `Audio.xxx_stop`: stops the stream and marks it as not to be resumed
    /// when an ME ends.
    pub fn stop_stream(&mut self, stream: Stream) {
        if let Some(track) = self.track_mut(stream) {
            track.stop();
        }
    }

    /// `Audio.xxx_fade`: fades the stream out over `ms` milliseconds and then
    /// stops it. A zero duration stops it right away.
    ///
    /// As in mkxp-z, a fade is ignored while another fade-out is running, and a
    /// paused stream (BGM under an ME) is stopped instead of faded.
    pub fn fade_stream(&mut self, stream: Stream, ms: u32) {
        let output_rate = self.output_rate;
        if let Some(track) = self.track_mut(stream) {
            track.fade_out(ms, output_rate);
        }
    }

    /// Position of the stream in seconds, as `Audio.bgm_pos` / `bgs_pos` see
    /// it; zero while stopped.
    ///
    /// This is what the listener hears, not where the decoder is: the frames
    /// buffered ahead of the play position are subtracted
    /// (`ALStream::queryOffset` reports played frames the same way).
    pub fn stream_position(&self, stream: Stream) -> f64 {
        match self.track(stream) {
            Some(track) => track.position(),
            None => 0.0,
        }
    }

    /// Base volume of the stream, `0..=100` (`Audio.bgm_volume`); zero for a
    /// BGM track that does not exist.
    pub fn stream_volume(&self, stream: Stream) -> i32 {
        match self.track(stream) {
            Some(track) => track.volume,
            None => 0,
        }
    }

    /// `Audio.bgm_volume =`: sets the base volume, clamped to `0..=100`, and
    /// leaves the stream playing.
    ///
    /// Like mkxp-z this does not change the volume the last `xxx_play` asked
    /// for, so a later `xxx_play` with that same volume is still
    /// [`PlayPlan::Unchanged`](PlayPlan) and keeps the new base volume.
    pub fn set_stream_volume(&mut self, stream: Stream, volume: i32) {
        if let Some(track) = self.track_mut(stream) {
            track.volume = clamp_volume(volume);
        }
    }

    /// True while the stream is actually playing.
    ///
    /// A BGM that an ME ducked out is paused, not playing, even though it will
    /// resume on its own.
    pub fn is_playing(&self, stream: Stream) -> bool {
        match self.track(stream) {
            Some(track) => track.state == State::Playing,
            None => false,
        }
    }

    /// `Audio.se_play`: plays `pcm` on the first free voice.
    ///
    /// When every voice is busy the one already playing the same clip is
    /// overtaken, and if there is none, the voice at the front of the priority
    /// list (the least recently used one). A clip is the same when `key` or the
    /// [`Pcm`] matches, mirroring mkxp-z's filename-keyed buffer cache.
    pub fn play_se(&mut self, key: &str, pcm: Arc<Pcm>, volume: i32, pitch: i32) {
        let volume = clamp_volume(volume);
        let pitch = clamp_pitch(pitch);
        let count = self.voices.len();

        // First free voice in priority order.
        let mut slot = count;
        for (index, voice) in self.se_order.iter().enumerate() {
            if !self.voices[*voice].is_playing() {
                slot = index;
                break;
            }
        }

        // Otherwise the lowest priority voice with the same clip. The loop runs
        // to the end on purpose: mkxp-z keeps the last match, not the first.
        if slot == count {
            for (index, voice) in self.se_order.iter().enumerate() {
                if self.voices[*voice].plays(key, &pcm) {
                    slot = index;
                }
            }
        }

        // Otherwise the lowest priority voice of all.
        if slot == count {
            slot = 0;
        }

        let voice_index = self.se_order[slot];
        self.se_order[slot..].rotate_left(1);

        let output_rate = self.output_rate;
        self.voices[voice_index].start(key, pcm, volume, pitch, output_rate);
    }

    /// `Audio.se_stop`: stops every voice.
    pub fn stop_se(&mut self) {
        for voice in &mut self.voices {
            voice.stop();
        }
    }

    /// `Audio.reset`: stops every stream and voice and drops the ME ducking
    /// state.
    pub fn reset(&mut self) {
        for track in &mut self.bgm {
            track.stop();
            track.external = 1.0;
            track.ext_paused = false;
        }
        self.bgs.stop();
        self.bgs.external = 1.0;
        self.me.stop();
        self.me.external = 1.0;
        self.movie.stop();
        self.stop_se();
        self.duck = Duck::NotPlaying;
    }

    /// Volume of a group, `0.0..=1.0` (clamped; not a number becomes silence).
    pub fn set_group_volume(&mut self, group: Group, gain: f32) {
        let gain = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match group {
            Group::Music => self.music_gain = gain,
            Group::Effects => self.effects_gain = gain,
        }
    }

    /// Renders `out.len() / 2` frames of interleaved stereo into `out`,
    /// overwriting it, and advances every fade by that many frames.
    ///
    /// Called from the audio callback: it allocates nothing and cannot panic.
    ///
    /// All streams are summed and the result is hard clipped to `-1.0..=1.0`
    /// (samples that are not finite become silence).
    pub fn render(&mut self, out: &mut [f32]) {
        let frames = out.len() / CHANNELS;
        let output_rate = self.output_rate;
        let music = self.music_gain;
        let effects = self.effects_gain;

        for index in 0..frames {
            // Ducking runs first: a transition has to affect this very frame.
            self.step_duck();

            let mut left = 0.0f32;
            let mut right = 0.0f32;

            for track in &mut self.bgm {
                let gain = track.gain() * music;
                if let Some([l, r]) = track.next_sample(output_rate) {
                    left += l * gain;
                    right += r * gain;
                }
            }

            let gain = self.bgs.gain() * music;
            if let Some([l, r]) = self.bgs.next_sample(output_rate) {
                left += l * gain;
                right += r * gain;
            }

            let gain = self.me.gain() * music;
            if let Some([l, r]) = self.me.next_sample(output_rate) {
                left += l * gain;
                right += r * gain;
            }

            let gain = self.movie.gain() * music;
            if let Some([l, r]) = self.movie.next_sample(output_rate) {
                left += l * gain;
                right += r * gain;
            }

            for voice in &mut self.voices {
                if let Some([l, r]) = voice.next_sample() {
                    left += l * voice.gain * effects;
                    right += r * voice.gain * effects;
                }
            }

            out[index * CHANNELS] = clamp_sample(left);
            out[index * CHANNELS + 1] = clamp_sample(right);
        }

        // Mono leftovers of an odd buffer stay silent.
        for sample in &mut out[frames * CHANNELS..] {
            *sample = 0.0;
        }
    }

    fn track(&self, stream: Stream) -> Option<&Track> {
        match stream {
            Stream::Bgm(index) => self.bgm.get(index),
            Stream::Bgs => Some(&self.bgs),
            Stream::Me => Some(&self.me),
            Stream::Movie => Some(&self.movie),
        }
    }

    fn track_mut(&mut self, stream: Stream) -> Option<&mut Track> {
        match stream {
            Stream::Bgm(index) => self.bgm.get_mut(index),
            Stream::Bgs => Some(&mut self.bgs),
            Stream::Me => Some(&mut self.me),
            Stream::Movie => Some(&mut self.movie),
        }
    }

    /// One step of mkxp-z's `meWatchFun`, in output frames.
    fn step_duck(&mut self) {
        let output_rate = self.output_rate;
        let me_playing = self.me.state == State::Playing;

        match self.duck {
            Duck::NotPlaying => {
                if me_playing {
                    // An ME started: a BGM started from now on is held back
                    // until the ME ends (`extPaused`), and whatever is running
                    // ducks out.
                    for track in &mut self.bgm {
                        track.ext_paused = true;
                    }
                    self.duck = Duck::FadingOut { start: 1.0, pos: 0 };
                    self.apply_duck_gain(1.0);
                }
            }
            Duck::FadingOut { start, pos } => {
                if !me_playing {
                    // The ME ended while the BGM was still going down: fade it
                    // back up from wherever the ramp got to.
                    let gain = self.bgm[0].external;
                    self.apply_duck_gain(gain);
                    self.duck = Duck::FadingIn {
                        start: gain,
                        pos: 0,
                    };
                    return;
                }

                let frames = fade_frames(ME_FADE_OUT_MS, output_rate);
                if pos >= frames {
                    // Ducking done: hold the BGM paused (position and all)
                    // until the ME ends.
                    for track in &mut self.bgm {
                        track.external = 0.0;
                        if track.state == State::Playing {
                            track.state = State::Paused;
                        }
                    }
                    self.duck = Duck::MePlaying;
                    return;
                }

                let gain = (start - pos as f32 / frames as f32).max(0.0);
                self.apply_duck_gain(gain);
                self.duck = Duck::FadingOut {
                    start,
                    pos: pos + 1,
                };
            }
            Duck::MePlaying => {
                if me_playing {
                    return;
                }

                // The ME ended. A paused BGM resumes and fades back in; a
                // stopped one restarts only when it was not stopped on purpose
                // (`noResumeStop`), which is how a `bgm_play` issued during the
                // ME starts now. It starts at the beginning and without a
                // fade-in, exactly like `ALStream::play(0)` in the watch thread.
                let mut fade_in = false;
                for track in &mut self.bgm {
                    track.ext_paused = false;
                    match track.state {
                        State::Paused => {
                            track.state = State::Playing;
                            fade_in = true;
                        }
                        State::Stopped => {
                            track.external = 1.0;
                            if !track.no_resume_stop {
                                track.restart();
                            }
                        }
                        State::Playing => {}
                    }
                }

                if fade_in {
                    let gain = self.bgm[0].external;
                    self.apply_duck_gain(gain);
                    self.duck = Duck::FadingIn {
                        start: gain,
                        pos: 0,
                    };
                } else {
                    self.duck = Duck::NotPlaying;
                }
            }
            Duck::FadingIn { start, pos } => {
                // mkxp-z decides "the BGM stopped mid fade-in" from track 0
                // alone, and all tracks share one external volume; with the
                // usual single track that is the same thing.
                if self.bgm[0].state == State::Stopped {
                    for track in &mut self.bgm {
                        track.external = 1.0;
                    }
                    self.duck = Duck::NotPlaying;
                } else if me_playing {
                    // Another ME started mid fade-in: duck out again from the
                    // gain we are at.
                    for track in &mut self.bgm {
                        track.ext_paused = true;
                    }
                    let gain = self.bgm[0].external;
                    self.apply_duck_gain(gain);
                    self.duck = Duck::FadingOut {
                        start: gain,
                        pos: 0,
                    };
                } else if start >= 1.0 || pos >= fade_frames(ME_FADE_IN_MS, output_rate) {
                    self.apply_duck_gain(1.0);
                    self.duck = Duck::NotPlaying;
                } else {
                    let frames = fade_frames(ME_FADE_IN_MS, output_rate);
                    let gain = (start + pos as f32 / frames as f32).min(1.0);
                    self.apply_duck_gain(gain);
                    self.duck = Duck::FadingIn {
                        start,
                        pos: pos + 1,
                    };
                }
            }
        }
    }

    /// Every BGM track shares one external volume, as in mkxp-z.
    fn apply_duck_gain(&mut self, gain: f32) {
        for track in &mut self.bgm {
            track.external = gain;
        }
    }
}

/// State of the ME watch (`audio.cpp`, `MeWatchState`).
#[derive(Debug, Clone, Copy)]
enum Duck {
    NotPlaying,
    FadingOut { start: f32, pos: u64 },
    MePlaying,
    FadingIn { start: f32, pos: u64 },
}

/// Playback state of a stream, mirroring `ALStream::State` (minus `Closed`,
/// which is "no source yet" here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Stopped,
    Playing,
    /// Paused by the ME ducking; resumes on its own, position kept.
    Paused,
}

/// A running fade-out towards silence (`AudioStream::fade`).
#[derive(Debug, Clone, Copy)]
struct FadeOut {
    /// Frames already faded.
    pos: u64,
    /// Total frames of the fade.
    frames: u64,
}

/// The one second fade-in after a seek (`AudioStream::fadeIn`).
#[derive(Debug, Clone, Copy)]
struct FadeIn {
    pos: u64,
    frames: u64,
}

/// One BGM/BGS/ME stream (`AudioStream` in mkxp-z).
struct Track {
    /// Clip the caller identified last; only compared, never opened.
    key: String,
    source: Option<Box<dyn Source>>,
    resampler: Resampler,
    state: State,
    /// Base volume, `0..=100`.
    volume: i32,
    /// The volume the last `start` asked for (`AudioStream::current.volume`).
    requested_volume: i32,
    /// Pitch, `50..=150`; 100 is the source's own speed.
    pitch: i32,
    fade_out: Option<FadeOut>,
    fade_in: Option<FadeIn>,
    /// Volume owned by the ME ducking (`AudioStream::External`).
    external: f32,
    /// An ME paused this stream: a new `start` must not begin playing.
    ext_paused: bool,
    /// The stream was stopped on purpose: the ME must not restart it.
    no_resume_stop: bool,
}

impl Track {
    fn new() -> Self {
        Self {
            key: String::new(),
            source: None,
            resampler: Resampler::new(),
            state: State::Stopped,
            volume: 100,
            requested_volume: 100,
            pitch: 100,
            fade_out: None,
            fade_in: None,
            external: 1.0,
            ext_paused: false,
            no_resume_stop: false,
        }
    }

    /// `AudioStream::play`, first half: the decisions that need no source.
    fn prepare(&mut self, key: &str, volume: i32, pitch: i32) -> PlayPlan {
        let live = matches!(self.state, State::Playing | State::Paused);
        if !live || self.key != key || self.pitch != pitch {
            return PlayPlan::NeedsSource;
        }
        // mkxp-z compares the volume the last play asked for, not the base
        // volume a later `set_stream_volume` may have set.
        if self.requested_volume == volume {
            return PlayPlan::Unchanged;
        }
        self.volume = volume;
        self.requested_volume = volume;
        PlayPlan::VolumeUpdated
    }

    /// `AudioStream::play`, second half.
    #[allow(clippy::too_many_arguments)]
    fn start(
        &mut self,
        key: &str,
        source: Box<dyn Source>,
        volume: i32,
        pitch: i32,
        position: f64,
        output_rate: u32,
    ) {
        // play() terminates both fade threads first.
        self.fade_out = None;
        self.fade_in = None;

        self.key.clear();
        self.key.push_str(key);
        self.source = Some(source);
        self.resampler.reset();
        self.volume = volume;
        self.requested_volume = volume;
        self.pitch = pitch;

        if position > 0.0 {
            if let Some(source) = self.source.as_deref_mut() {
                source.seek(position);
            }
            self.fade_in = Some(FadeIn {
                pos: 0,
                frames: fade_frames(FADE_IN_MS, output_rate),
            });
        }

        if self.ext_paused {
            // An ME holds the BGM: load it, do not start it. The watch thread
            // starts it later (`noResumeStop = false` makes it eligible). Its
            // fade-in thread dies immediately on a stream that is not playing
            // and resets the fade-in gain to 1, so the fade-in is gone too.
            self.no_resume_stop = false;
            self.fade_in = None;
            self.state = State::Stopped;
        } else {
            self.state = State::Playing;
        }
    }

    /// `AudioStream::stop`.
    fn stop(&mut self) {
        self.no_resume_stop = true;
        self.end_playback();
    }

    /// Stops the stream and puts the fade factors back to 1, the way a fade
    /// thread leaves them when it sees the stream stop. The source stays
    /// loaded, so the ME watch can start it again.
    fn end_playback(&mut self) {
        self.state = State::Stopped;
        self.fade_out = None;
        self.fade_in = None;
        self.resampler.reset();
    }

    /// `AudioStream::fadeOut`.
    fn fade_out(&mut self, ms: u32, output_rate: u32) {
        self.no_resume_stop = true;

        if self.fade_out.is_some() {
            return;
        }

        match self.state {
            State::Paused => {
                // A paused BGM has no fade to run: stop it.
                self.end_playback();
                return;
            }
            State::Stopped => return,
            State::Playing => {}
        }

        if ms == 0 {
            self.end_playback();
            return;
        }

        self.fade_out = Some(FadeOut {
            pos: 0,
            frames: fade_frames(ms, output_rate),
        });
    }

    /// Starts the loaded source from its beginning, without fades: what the ME
    /// watch does with a BGM that was started while the ME played.
    fn restart(&mut self) {
        let Some(source) = self.source.as_deref_mut() else {
            return;
        };
        source.seek(0.0);
        self.resampler.reset();
        self.fade_out = None;
        self.fade_in = None;
        self.state = State::Playing;
    }

    /// Full gain of this stream for the current frame.
    fn gain(&self) -> f32 {
        let base = self.volume as f32 / 100.0;
        let fade_out = match self.fade_out {
            None => 1.0,
            Some(fade) => (1.0 - fade.pos as f32 / fade.frames as f32).max(0.0),
        };
        let fade_in = match self.fade_in {
            None => 1.0,
            Some(fade) => (fade.pos as f32 / fade.frames as f32).min(1.0),
        };
        base * fade_out * fade_in * self.external
    }

    /// The stream's frame for this output frame, advancing its fades.
    ///
    /// `None` when the stream is not playing, or when it just ran out (which
    /// stops it).
    fn next_sample(&mut self, output_rate: u32) -> Option<[f32; 2]> {
        if self.state != State::Playing {
            return None;
        }

        let pitch = self.pitch;
        let rate = self.source.as_deref().map(Source::sample_rate)?;
        let ratio = playback_ratio(rate, pitch, output_rate);
        let sample = {
            let source = self.source.as_deref_mut()?;
            self.resampler.next(source, ratio)
        };
        let Some(sample) = sample else {
            // The data source is exhausted: the stream stops (ALStream::stop).
            self.end_playback();
            return None;
        };

        let mut finished_fade = false;
        if let Some(fade) = &mut self.fade_out {
            fade.pos += 1;
            finished_fade = fade.pos >= fade.frames;
        }
        let mut fade_in_done = false;
        if let Some(fade) = &mut self.fade_in {
            fade.pos += 1;
            fade_in_done = fade.pos >= fade.frames;
        }
        if fade_in_done {
            self.fade_in = None;
        }
        if finished_fade {
            // The fade reached silence: the stream stops and the fade factors
            // go back to 1, like the fade thread does before it exits.
            self.end_playback();
        }

        Some(sample)
    }

    /// Heard position in seconds (`AudioStream::playingOffset`).
    fn position(&self) -> f64 {
        if self.state == State::Stopped {
            return 0.0;
        }
        let Some(source) = self.source.as_deref() else {
            return 0.0;
        };
        let rate = source.sample_rate();
        if rate == 0 {
            return 0.0;
        }
        let pending = self.resampler.unplayed_frames() / f64::from(rate);
        (source.position() - pending).max(0.0)
    }
}

/// One SE voice (`SoundEmitter`'s sources).
#[derive(Default)]
struct Voice {
    /// Clip key the caller played (`SoundBuffer::key`), for the same-clip
    /// voice stealing rule.
    key: String,
    source: Option<PcmSource>,
    /// The clip this voice plays, for the same-clip voice stealing rule.
    pcm: Option<Arc<Pcm>>,
    resampler: Resampler,
    /// `volume / 100`.
    gain: f32,
    /// Source frames per output frame, from the clip's rate and the pitch.
    ratio: f64,
}

impl Voice {
    fn start(&mut self, key: &str, pcm: Arc<Pcm>, volume: i32, pitch: i32, output_rate: u32) {
        self.key.clear();
        self.key.push_str(key);
        self.ratio = playback_ratio(pcm.rate, pitch, output_rate);
        self.gain = volume as f32 / 100.0;
        self.resampler.reset();
        self.source = Some(PcmSource::new(Arc::clone(&pcm)));
        self.pcm = Some(pcm);
    }

    fn stop(&mut self) {
        self.source = None;
        self.pcm = None;
        self.resampler.reset();
    }

    fn is_playing(&self) -> bool {
        self.source.is_some() && !self.resampler.finished()
    }

    /// Whether this voice plays the same clip: same key or the same decoded
    /// clip. mkxp-z compares the buffers its filename-keyed cache handed out,
    /// so an evicted and re-decoded clip still counts as the same sound.
    fn plays(&self, key: &str, pcm: &Arc<Pcm>) -> bool {
        self.pcm.is_some() && (self.key == key || self.plays_pcm(pcm))
    }

    fn plays_pcm(&self, pcm: &Arc<Pcm>) -> bool {
        self.pcm
            .as_ref()
            .is_some_and(|playing| Arc::ptr_eq(playing, pcm))
    }

    fn next_sample(&mut self) -> Option<[f32; 2]> {
        let ratio = self.ratio;
        let source = self.source.as_mut()?;
        self.resampler.next(source, ratio)
    }
}

/// Clamps a volume to the RGSS range.
fn clamp_volume(volume: i32) -> i32 {
    volume.clamp(0, 100)
}

/// Clamps a pitch to the RGSS range; 100 plays at the source's own speed.
fn clamp_pitch(pitch: i32) -> i32 {
    pitch.clamp(50, 150)
}

/// Source frames consumed per output frame.
fn playback_ratio(source_rate: u32, pitch: i32, output_rate: u32) -> f64 {
    if source_rate == 0 {
        // A source that claims no rate would freeze playback; play it 1:1
        // instead of dividing by zero.
        return 1.0;
    }
    f64::from(source_rate) * f64::from(pitch) / 100.0 / f64::from(output_rate.max(1))
}

/// Number of output frames a fade of `ms` milliseconds lasts, at least one.
fn fade_frames(ms: u32, output_rate: u32) -> u64 {
    let frames = u64::from(ms) * u64::from(output_rate) / 1000;
    frames.max(1)
}

/// Hard clips a mixed sample; anything not finite is silence.
fn clamp_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic source: frame `n` carries `base + n * step` on both
    /// channels, forever or for `frames` frames.
    struct TestSource {
        rate: u32,
        base: f32,
        step: f32,
        pos: usize,
        frames: Option<usize>,
        looped: bool,
    }

    impl TestSource {
        /// A constant tone that never ends, at 1 kHz.
        fn tone(value: f32) -> Self {
            Self::tone_at(1000, value)
        }

        fn tone_at(rate: u32, value: f32) -> Self {
            Self {
                rate,
                base: value,
                step: 0.0,
                pos: 0,
                frames: None,
                looped: false,
            }
        }

        /// A ramp that never ends, for measuring the read position.
        fn ramp(rate: u32, step: f32) -> Self {
            Self {
                rate,
                base: 0.0,
                step,
                pos: 0,
                frames: None,
                looped: false,
            }
        }

        /// A one-shot clip of `frames` frames, like an ME.
        fn one_shot(rate: u32, value: f32, frames: usize) -> Self {
            Self {
                frames: Some(frames),
                ..Self::tone_at(rate, value)
            }
        }
    }

    impl Source for TestSource {
        fn sample_rate(&self) -> u32 {
            self.rate
        }

        fn read(&mut self, out: &mut [f32]) -> usize {
            let wanted = out.len() / CHANNELS;
            let mut written = 0;
            while written < wanted {
                if let Some(frames) = self.frames
                    && self.pos >= frames
                {
                    if !self.looped {
                        break;
                    }
                    self.pos = 0;
                }
                let value = self.base + self.pos as f32 * self.step;
                out[written * CHANNELS] = value;
                out[written * CHANNELS + 1] = value;
                self.pos += 1;
                written += 1;
            }
            written
        }

        fn seek(&mut self, seconds: f64) {
            self.pos = (seconds.max(0.0) * f64::from(self.rate)) as usize;
            if let Some(frames) = self.frames {
                self.pos = self.pos.min(frames);
            }
        }

        fn position(&self) -> f64 {
            self.pos as f64 / f64::from(self.rate)
        }
    }

    /// A clip that SE voices can share, `frames` frames of `value` at `rate`.
    fn clip(rate: u32, value: f32, frames: usize) -> Arc<Pcm> {
        Arc::new(Pcm {
            rate,
            samples: vec![value; frames * CHANNELS],
        })
    }

    fn new_mixer(rate: u32) -> Mixer {
        Mixer::new(rate, MixerConfig::default())
    }

    /// `Audio.xxx_play` in one go.
    fn start(
        mixer: &mut Mixer,
        stream: Stream,
        key: &str,
        source: TestSource,
        volume: i32,
        pitch: i32,
        position: f64,
    ) {
        assert_eq!(
            mixer.prepare_stream(stream, key, volume, pitch),
            PlayPlan::NeedsSource,
            "starting {stream:?} should need a source"
        );
        mixer.start_stream(stream, key, Box::new(source), volume, pitch, position);
    }

    /// Renders one frame and returns its left sample.
    fn frame(mixer: &mut Mixer) -> f32 {
        let mut out = [0.0f32; CHANNELS];
        mixer.render(&mut out);
        out[0]
    }

    /// Renders `frames` frames one at a time, returning the left channel.
    fn record(mixer: &mut Mixer, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames);
        for _ in 0..frames {
            out.push(frame(mixer));
        }
        out
    }

    fn render(mixer: &mut Mixer, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * CHANNELS];
        mixer.render(&mut out);
        out
    }

    fn left(out: &[f32]) -> Vec<f32> {
        out.iter().step_by(CHANNELS).copied().collect()
    }

    fn close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "expected {expected}, got {actual}"
        );
    }

    fn all_close(out: &[f32], expected: f32) {
        for (index, sample) in out.iter().enumerate() {
            assert!(
                (sample - expected).abs() < 1e-6,
                "frame {index}: expected {expected}, got {sample}"
            );
        }
    }

    fn all_silent(out: &[f32]) {
        assert!(
            out.iter().all(|sample| sample.abs() < 1e-6),
            "expected silence, got {out:?}"
        );
    }

    #[test]
    fn play_renders_the_source() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        assert!(mixer.is_playing(Stream::Bgm(0)));

        let out = render(&mut mixer, 8);
        all_close(&left(&out), 0.5);
        // The source writes the same value to both channels here.
        all_close(&out, 0.5);
    }

    #[test]
    fn silence_when_nothing_plays() {
        let mut mixer = new_mixer(1000);
        let out = render(&mut mixer, 64);
        all_silent(&out);
    }

    #[test]
    fn volume_is_clamped_and_gain_is_linear() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            250,
            100,
            0.0,
        );
        assert_eq!(mixer.stream_volume(Stream::Bgm(0)), 100);
        close(frame(&mut mixer), 0.5);

        mixer.set_stream_volume(Stream::Bgm(0), 50);
        assert_eq!(mixer.stream_volume(Stream::Bgm(0)), 50);
        close(frame(&mut mixer), 0.25);

        mixer.set_stream_volume(Stream::Bgm(0), -10);
        assert_eq!(mixer.stream_volume(Stream::Bgm(0)), 0);
        close(frame(&mut mixer), 0.0);

        mixer.set_stream_volume(Stream::Bgm(0), 101);
        assert_eq!(mixer.stream_volume(Stream::Bgm(0)), 100);
        close(frame(&mut mixer), 0.5);
    }

    #[test]
    fn pitch_is_clamped() {
        // Pitch 20 is below the RGSS range: it plays at 50, half speed.
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            20,
            0.0,
        );
        let _ = record(&mut mixer, 10);
        close(mixer.stream_position(Stream::Bgm(0)) as f32, 0.005);

        // Pitch 200 is above it: 150, one and a half times the speed.
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            200,
            0.0,
        );
        let _ = record(&mut mixer, 4);
        close(mixer.stream_position(Stream::Bgm(0)) as f32, 0.006);
    }

    #[test]
    fn prepare_stream_plans() {
        let mut mixer = new_mixer(1000);
        assert_eq!(
            mixer.prepare_stream(Stream::Bgm(0), "theme", 100, 100),
            PlayPlan::NeedsSource
        );
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );

        // Still running with the same parameters.
        assert_eq!(
            mixer.prepare_stream(Stream::Bgm(0), "theme", 100, 100),
            PlayPlan::Unchanged
        );

        // Volume only: updated in place, no new source.
        assert_eq!(
            mixer.prepare_stream(Stream::Bgm(0), "theme", 40, 100),
            PlayPlan::VolumeUpdated
        );
        assert_eq!(mixer.stream_volume(Stream::Bgm(0)), 40);
        assert!(mixer.is_playing(Stream::Bgm(0)));
        close(frame(&mut mixer), 0.2);

        // Another pitch or another clip needs a source.
        assert_eq!(
            mixer.prepare_stream(Stream::Bgm(0), "theme", 40, 110),
            PlayPlan::NeedsSource
        );
        assert_eq!(
            mixer.prepare_stream(Stream::Bgm(0), "other", 40, 100),
            PlayPlan::NeedsSource
        );

        // A stopped stream always needs a source, even with the same clip.
        mixer.stop_stream(Stream::Bgm(0));
        assert_eq!(
            mixer.prepare_stream(Stream::Bgm(0), "theme", 40, 100),
            PlayPlan::NeedsSource
        );
    }

    #[test]
    fn prepare_compares_the_volume_the_last_play_asked_for() {
        // mkxp-z's play() compares against `current.volume`, which
        // `bgm_set_volume` does not touch: a later play with the original
        // volume is a no-op and keeps the new base volume.
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        mixer.set_stream_volume(Stream::Bgm(0), 20);
        assert_eq!(
            mixer.prepare_stream(Stream::Bgm(0), "theme", 100, 100),
            PlayPlan::Unchanged
        );
        assert_eq!(mixer.stream_volume(Stream::Bgm(0)), 20);
    }

    #[test]
    fn resampling_consumes_the_right_source_frames() {
        // 22050 Hz source into a 48 kHz mixer: a ramp makes the read position
        // visible in the samples themselves.
        let mut mixer = Mixer::new(48000, MixerConfig::default());
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::ramp(22050, 1e-5),
            100,
            100,
            0.0,
        );
        let output_rate = 48000.0f64;
        let ratio = 22050.0 / output_rate;

        let out = left(&render(&mut mixer, 48000));
        for index in [1usize, 1000, 47_999] {
            let expected = index as f32 * ratio as f32 * 1e-5;
            close(out[index], expected);
        }
        // The played position, in source frames.
        let played = mixer.stream_position(Stream::Bgm(0)) * 22050.0;
        assert!(
            (played - 48000.0 * ratio).abs() < 1.0,
            "played {played} source frames"
        );

        // The same at pitch 150: one and a half times as many source frames.
        let mut mixer = Mixer::new(48000, MixerConfig::default());
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::ramp(22050, 1e-5),
            100,
            150,
            0.0,
        );
        let ratio = 22050.0 * 1.5 / output_rate;
        let out = left(&render(&mut mixer, 48000));
        for index in [1usize, 1000, 47_999] {
            let expected = index as f32 * ratio as f32 * 1e-5;
            close(out[index], expected);
        }
        let played = mixer.stream_position(Stream::Bgm(0)) * 22050.0;
        assert!(
            (played - 48000.0 * ratio).abs() < 1.0,
            "played {played} source frames"
        );
    }

    #[test]
    fn render_is_chunk_independent() {
        let mut once = Mixer::new(48000, MixerConfig::default());
        start(
            &mut once,
            Stream::Bgm(0),
            "theme",
            TestSource::ramp(22050, 1e-5),
            100,
            130,
            0.0,
        );
        let whole = render(&mut once, 4000);

        let mut chunked = Mixer::new(48000, MixerConfig::default());
        start(
            &mut chunked,
            Stream::Bgm(0),
            "theme",
            TestSource::ramp(22050, 1e-5),
            100,
            130,
            0.0,
        );
        let mut pieces = Vec::new();
        for _ in 0..200 {
            pieces.extend(render(&mut chunked, 20));
        }

        assert_eq!(whole, pieces);
    }

    #[test]
    fn fade_out_reaches_zero_and_stops() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        let _ = record(&mut mixer, 4);

        mixer.fade_stream(Stream::Bgm(0), 100);
        let out = record(&mut mixer, 100);
        close(out[0], 0.5);
        close(out[50], 0.25);
        close(out[99], 0.005);

        // The fade reached silence: the stream stopped, the fade factor is back
        // to 1 (not that it matters once stopped).
        assert!(!mixer.is_playing(Stream::Bgm(0)));
        let out = record(&mut mixer, 8);
        all_silent(&out);
    }

    #[test]
    fn fade_out_with_zero_ms_stops_now() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        let _ = frame(&mut mixer);
        mixer.fade_stream(Stream::Bgm(0), 0);
        assert!(!mixer.is_playing(Stream::Bgm(0)));
        all_silent(&record(&mut mixer, 4));
    }

    #[test]
    fn fade_on_a_stopped_stream_is_ignored() {
        let mut mixer = new_mixer(1000);
        // Never opened, out of range, then stopped after playing.
        mixer.fade_stream(Stream::Bgm(0), 100);
        mixer.fade_stream(Stream::Bgm(7), 100);
        assert!(!mixer.is_playing(Stream::Bgm(0)));

        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        mixer.stop_stream(Stream::Bgm(0));
        mixer.fade_stream(Stream::Bgm(0), 100);
        assert!(!mixer.is_playing(Stream::Bgm(0)));
        all_silent(&record(&mut mixer, 4));
    }

    #[test]
    fn a_second_fade_is_ignored_while_one_runs() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        mixer.fade_stream(Stream::Bgm(0), 100);
        let _ = record(&mut mixer, 40);

        // A running fade-out keeps its own duration.
        mixer.fade_stream(Stream::Bgm(0), 500);
        let out = record(&mut mixer, 10);
        close(out[0], 0.5 * 0.6);
        close(out[9], 0.5 * 0.51);

        let _ = record(&mut mixer, 60);
        assert!(!mixer.is_playing(Stream::Bgm(0)));
    }

    #[test]
    fn start_with_position_seeks_and_fades_in() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            2.0,
        );
        close(mixer.stream_position(Stream::Bgm(0)) as f32, 2.0);

        // A one second fade-in from silence.
        let out = record(&mut mixer, 1000);
        close(out[0], 0.0);
        close(out[500], 0.25);
        close(out[999], 0.5 * 0.999);
        close(frame(&mut mixer), 0.5);

        // The position kept advancing from the seek point.
        close(mixer.stream_position(Stream::Bgm(0)) as f32, 3.001);
    }

    #[test]
    fn start_cancels_a_running_fade() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        mixer.fade_stream(Stream::Bgm(0), 100);
        let _ = record(&mut mixer, 50);

        // Restarting with another clip drops the fade.
        start(
            &mut mixer,
            Stream::Bgm(0),
            "other",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        all_close(&record(&mut mixer, 4), 0.5);
        assert!(mixer.is_playing(Stream::Bgm(0)));
    }

    #[test]
    fn me_ducking_timings() {
        // One output frame is one millisecond here, so 200 ms out and 1000 ms
        // back in are frame counts.
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        let _ = record(&mut mixer, 100);

        start(
            &mut mixer,
            Stream::Me,
            "fanfare",
            TestSource::one_shot(1000, 0.5, 1000),
            100,
            100,
            0.0,
        );

        // The ME lasts 1000 frames and the BGM is back to full after another
        // 1002.
        let out = record(&mut mixer, 2100);

        // First frame: BGM still at full gain plus the ME.
        close(out[0], 1.0);
        // Halfway down the 200 ms ramp.
        close(out[100], 0.5 + 0.5 * (1.0 - 99.0 / 200.0));
        // Last frame before the BGM is paused.
        close(out[200], 0.5 + 0.5 * (1.0 - 199.0 / 200.0));
        // Ducked out completely: only the ME is audible.
        close(out[201], 0.5);
        close(out[999], 0.5);
        // The ME ran out: nothing at all for the two frames it takes the watch
        // to notice and to start the fade-in.
        close(out[1000], 0.0);
        close(out[1001], 0.0);
        // Fading back in over 1000 frames.
        close(out[1502], 0.25);
        close(out[2002], 0.5);
        close(out[2099], 0.5);
    }

    #[test]
    fn me_pauses_the_bgm_and_keeps_its_position() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        let _ = record(&mut mixer, 100);
        close(mixer.stream_position(Stream::Bgm(0)) as f32, 0.1);

        start(
            &mut mixer,
            Stream::Me,
            "fanfare",
            TestSource::one_shot(1000, 0.4, 1000),
            100,
            100,
            0.0,
        );
        // Through the 200 ms duck-out ramp and the frame it pauses on.
        let _ = record(&mut mixer, 202);

        // Paused, not playing, and paused at the frame it stopped at.
        assert!(!mixer.is_playing(Stream::Bgm(0)));
        let paused = mixer.stream_position(Stream::Bgm(0));
        close(paused as f32, 0.301);

        // A play request for the same clip is still "unchanged" while paused.
        assert_eq!(
            mixer.prepare_stream(Stream::Bgm(0), "theme", 100, 100),
            PlayPlan::Unchanged
        );

        // Whatever happens, a paused BGM does not move.
        all_close(&record(&mut mixer, 300), 0.4);
        assert_eq!(mixer.stream_position(Stream::Bgm(0)), paused);

        // The ME ends, the BGM resumes where it was and fades back in.
        let _ = record(&mut mixer, 1520);
        assert!(mixer.is_playing(Stream::Bgm(0)));
        close(frame(&mut mixer), 0.5);
        assert!(
            mixer.stream_position(Stream::Bgm(0)) > paused,
            "resumed after the pause"
        );
    }

    #[test]
    fn bgm_started_during_me_starts_after_it() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Me,
            "fanfare",
            TestSource::one_shot(1000, 0.4, 1000),
            100,
            100,
            0.0,
        );
        let _ = record(&mut mixer, 10);

        // Loaded but held back by the running ME.
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        assert!(!mixer.is_playing(Stream::Bgm(0)));
        all_close(&record(&mut mixer, 100), 0.4);

        // It starts as soon as the ME ends, from the beginning and at full
        // volume: the ME watch plays it like `ALStream::play(0)`.
        let _ = record(&mut mixer, 890);
        let out = record(&mut mixer, 40);
        close(out[0], 0.0);
        all_close(&out[1..], 0.5);
        assert!(mixer.is_playing(Stream::Bgm(0)));
        close(mixer.stream_position(Stream::Bgm(0)) as f32, 0.039);
    }

    #[test]
    fn bgm_stopped_during_me_does_not_resume() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        let _ = record(&mut mixer, 10);
        start(
            &mut mixer,
            Stream::Me,
            "fanfare",
            TestSource::one_shot(1000, 0.4, 1000),
            100,
            100,
            0.0,
        );
        let _ = record(&mut mixer, 202);
        assert!(!mixer.is_playing(Stream::Bgm(0)));

        mixer.stop_stream(Stream::Bgm(0));

        // 202 + 699 = 901 of the ME's 1000 frames.
        let _ = record(&mut mixer, 699);
        let out = record(&mut mixer, 120);
        // The last ME frames, the frame where it ran out, then silence: the
        // watch must not resurrect a BGM that was stopped on purpose.
        close(out[98], 0.4);
        all_silent(&out[99..]);
        assert!(!mixer.is_playing(Stream::Bgm(0)));
    }

    #[test]
    fn me_restarting_during_fade_in_fades_out_again() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        let _ = record(&mut mixer, 10);

        // A short ME: out over 200 ms, 299 more frames of ME, then the BGM
        // fades back in.
        start(
            &mut mixer,
            Stream::Me,
            "fanfare",
            TestSource::one_shot(1000, 0.4, 500),
            100,
            100,
            0.0,
        );
        // 500 ME frames, the frame it ran out on, then 600 frames of fade-in.
        let _ = record(&mut mixer, 1101);

        let before = frame(&mut mixer);
        assert!(before > 0.2 && before < 0.45, "mid fade-in: {before}");

        // A second ME mid fade-in ducks out again from the gain we are at.
        start(
            &mut mixer,
            Stream::Me,
            "second",
            TestSource::one_shot(1000, 0.3, 1000),
            100,
            100,
            0.0,
        );
        let out = record(&mut mixer, 60);
        assert!(
            out[0] > out[59],
            "expected the BGM to fade down: {} -> {}",
            out[0],
            out[59]
        );

        // Down to nothing, held paused while the second ME plays. The ramp
        // has ~140 frames to go, so only the tail is the ME on its own.
        let out = record(&mut mixer, 260);
        all_close(&out[160..], 0.3);
        assert!(!mixer.is_playing(Stream::Bgm(0)));
    }

    #[test]
    fn a_movie_feed_plays_and_ends_when_closed() {
        let mut mixer = new_mixer(1000);
        let (feed, source) = crate::source::Feed::new(1000);
        feed.push(&[0.5; 20]);
        mixer.start_stream(Stream::Movie, "movie", Box::new(source), 100, 100, 0.0);

        let out = render(&mut mixer, 10);
        all_close(&out[..20], 0.5);
        all_silent(&out[20..]);
        assert!(
            mixer.is_playing(Stream::Movie),
            "dry but open: still playing"
        );

        // The resampler reads ahead, so the end is heard after what it holds.
        feed.close();
        render(&mut mixer, 4096);
        assert!(!mixer.is_playing(Stream::Movie));
    }

    #[test]
    fn bgs_is_not_ducked() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        start(
            &mut mixer,
            Stream::Bgs,
            "rain",
            TestSource::tone(0.25),
            100,
            100,
            0.0,
        );
        start(
            &mut mixer,
            Stream::Me,
            "fanfare",
            TestSource::one_shot(1000, 0.125, 1000),
            100,
            100,
            0.0,
        );

        let out = record(&mut mixer, 400);
        // Deep inside the ME: the BGM is gone, the BGS is untouched.
        close(out[350], 0.25 + 0.125);
        assert!(mixer.is_playing(Stream::Bgs));
    }

    #[test]
    fn se_plays_and_stops() {
        let mut mixer = new_mixer(1000);
        mixer.play_se("hit", clip(1000, 0.5, 1000), 100, 100);
        all_close(&record(&mut mixer, 4), 0.5);

        mixer.stop_se();
        all_silent(&record(&mut mixer, 4));
    }

    #[test]
    fn se_prefers_a_free_voice() {
        let mut mixer = Mixer::new(
            1000,
            MixerConfig {
                bgm_tracks: 1,
                se_voices: 3,
            },
        );
        let a = clip(1000, 0.5, 1000);
        let b = clip(1000, 0.25, 1000);
        mixer.play_se("a", Arc::clone(&a), 100, 100);
        mixer.play_se("b", Arc::clone(&b), 100, 100);
        close(frame(&mut mixer), 0.75);

        // A third voice is still free: nobody is stolen.
        mixer.play_se("c", clip(1000, 0.125, 1000), 100, 100);
        close(frame(&mut mixer), 0.875);
    }

    #[test]
    fn se_steals_the_oldest_voice() {
        let mut mixer = Mixer::new(
            1000,
            MixerConfig {
                bgm_tracks: 1,
                se_voices: 3,
            },
        );
        mixer.play_se("a", clip(1000, 0.5, 1000), 100, 100);
        mixer.play_se("b", clip(1000, 0.25, 1000), 100, 100);
        mixer.play_se("c", clip(1000, 0.125, 1000), 100, 100);
        close(frame(&mut mixer), 0.875);

        // All voices busy, no matching clip: the least recently used voice
        // ("a") is overtaken.
        mixer.play_se("d", clip(1000, 0.4, 1000), 100, 100);
        close(frame(&mut mixer), 0.25 + 0.125 + 0.4);
    }

    #[test]
    fn se_reuses_the_voice_playing_the_same_clip() {
        let mut mixer = Mixer::new(
            1000,
            MixerConfig {
                bgm_tracks: 1,
                se_voices: 3,
            },
        );
        let a = clip(1000, 0.5, 1000);
        // a on voice 0, b on voice 1, a again on voice 2.
        mixer.play_se("a", Arc::clone(&a), 100, 100);
        mixer.play_se("b", clip(1000, 0.25, 1000), 100, 100);
        mixer.play_se("a", Arc::clone(&a), 12, 100);
        // The same clip again: mkxp-z keeps the last match in priority order,
        // which is the newer of the two "a" voices.
        mixer.play_se("a", Arc::clone(&a), 25, 100);

        close(frame(&mut mixer), 0.5 + 0.25 + 0.125);
    }

    #[test]
    fn se_matches_a_redecoded_clip_by_key() {
        let mut mixer = Mixer::new(
            1000,
            MixerConfig {
                bgm_tracks: 1,
                se_voices: 3,
            },
        );
        mixer.play_se("a", clip(1000, 0.5, 1000), 100, 100);
        mixer.play_se("b", clip(1000, 0.25, 1000), 100, 100);
        mixer.play_se("c", clip(1000, 0.125, 1000), 100, 100);
        close(frame(&mut mixer), 0.875);

        // The caller's cache dropped and re-decoded "b": a fresh Pcm plays the
        // clip of the voice that is playing it, not the oldest voice.
        mixer.play_se("b", clip(1000, 0.2, 1000), 100, 100);
        close(frame(&mut mixer), 0.5 + 0.2 + 0.125);
    }

    #[test]
    fn se_resamples_a_pcm_at_its_own_rate() {
        // One second of a 22050 Hz clip rendered at 48 kHz lasts 48000 frames.
        let mut mixer = Mixer::new(48000, MixerConfig::default());
        mixer.play_se("hit", clip(22050, 0.5, 22050), 100, 100);

        let head = record(&mut mixer, 47000);
        all_close(&head, 0.5);
        let tail = record(&mut mixer, 2000);
        close(tail[0], 0.5);
        all_silent(&tail[1800..]);
    }

    #[test]
    fn group_volumes_scale_and_clamp() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        start(
            &mut mixer,
            Stream::Bgs,
            "rain",
            TestSource::tone(0.25),
            100,
            100,
            0.0,
        );
        mixer.play_se("hit", clip(1000, 0.5, 1000), 100, 100);

        mixer.set_group_volume(Group::Music, 0.5);
        mixer.set_group_volume(Group::Effects, 0.25);
        close(frame(&mut mixer), 0.25 + 0.125 + 0.125);

        mixer.set_group_volume(Group::Music, 2.0);
        close(frame(&mut mixer), 0.5 + 0.25 + 0.125);

        mixer.set_group_volume(Group::Music, -1.0);
        close(frame(&mut mixer), 0.125);

        mixer.set_group_volume(Group::Music, f32::NAN);
        close(frame(&mut mixer), 0.125);

        // The ME belongs to the music group too.
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Me,
            "fanfare",
            TestSource::tone(0.4),
            100,
            100,
            0.0,
        );
        mixer.set_group_volume(Group::Music, 0.5);
        close(frame(&mut mixer), 0.2);
        mixer.set_group_volume(Group::Effects, 0.0);
        close(frame(&mut mixer), 0.2);
    }

    #[test]
    fn output_is_clamped() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.8),
            100,
            100,
            0.0,
        );
        start(
            &mut mixer,
            Stream::Bgs,
            "rain",
            TestSource::tone(0.8),
            100,
            100,
            0.0,
        );
        mixer.play_se("hit", clip(1000, 0.8, 1000), 100, 100);

        let out = render(&mut mixer, 2);
        close(out[0], 1.0);
        close(out[1], 1.0);

        // Negative samples clip as well.
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(-0.8),
            100,
            100,
            0.0,
        );
        start(
            &mut mixer,
            Stream::Bgs,
            "rain",
            TestSource::tone(-0.8),
            100,
            100,
            0.0,
        );
        close(frame(&mut mixer), -1.0);

        // SE voices are summed and clipped too.
        let mut mixer = new_mixer(1000);
        mixer.play_se("a", clip(1000, 0.9, 1000), 100, 100);
        mixer.play_se("b", clip(1000, 0.9, 1000), 100, 100);
        close(frame(&mut mixer), 1.0);
    }

    #[test]
    fn reset_silences_everything_and_clears_ducking() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        start(
            &mut mixer,
            Stream::Bgs,
            "rain",
            TestSource::tone(0.25),
            100,
            100,
            0.0,
        );
        start(
            &mut mixer,
            Stream::Me,
            "fanfare",
            TestSource::one_shot(1000, 0.125, 1000),
            100,
            100,
            0.0,
        );
        mixer.play_se("hit", clip(1000, 0.5, 1000), 100, 100);
        let _ = record(&mut mixer, 300);

        mixer.reset();
        assert!(!mixer.is_playing(Stream::Bgm(0)));
        assert!(!mixer.is_playing(Stream::Bgs));
        assert!(!mixer.is_playing(Stream::Me));
        all_silent(&record(&mut mixer, 8));

        // Ducking is gone with it: a new BGM plays at full volume at once.
        start(
            &mut mixer,
            Stream::Bgm(0),
            "again",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        close(frame(&mut mixer), 0.5);
        assert!(mixer.is_playing(Stream::Bgm(0)));
    }

    #[test]
    fn out_of_range_bgm_track_is_ignored() {
        let mut mixer = new_mixer(1000);
        for stream in [Stream::Bgm(5), Stream::Bgm(usize::MAX)] {
            assert_eq!(
                mixer.prepare_stream(stream, "theme", 100, 100),
                PlayPlan::Unchanged
            );
            mixer.start_stream(
                stream,
                "theme",
                Box::new(TestSource::tone(0.5)),
                100,
                100,
                0.0,
            );
            mixer.stop_stream(stream);
            mixer.fade_stream(stream, 100);
            mixer.set_stream_volume(stream, 50);
            assert!(!mixer.is_playing(stream));
            assert_eq!(mixer.stream_position(stream), 0.0);
            assert_eq!(mixer.stream_volume(stream), 0);
        }
        all_silent(&record(&mut mixer, 4));

        // Track zero is unaffected.
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        close(frame(&mut mixer), 0.5);
    }

    #[test]
    fn stream_position_is_zero_when_stopped() {
        let mut mixer = new_mixer(1000);
        assert_eq!(mixer.stream_position(Stream::Bgm(0)), 0.0);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        let _ = record(&mut mixer, 40);
        close(mixer.stream_position(Stream::Bgm(0)) as f32, 0.04);
        mixer.stop_stream(Stream::Bgm(0));
        assert_eq!(mixer.stream_position(Stream::Bgm(0)), 0.0);
    }

    #[test]
    fn render_handles_an_odd_buffer() {
        let mut mixer = new_mixer(1000);
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        let mut out = [0.0f32; 5];
        mixer.render(&mut out);
        close(out[0], 0.5);
        close(out[2], 0.5);
        close(out[4], 0.0);
    }

    #[test]
    fn mixer_config_is_clamped() {
        // No division by zero, and `play_se` always has a voice to use.
        let mut mixer = Mixer::new(
            0,
            MixerConfig {
                bgm_tracks: 0,
                se_voices: 0,
            },
        );
        start(
            &mut mixer,
            Stream::Bgm(0),
            "theme",
            TestSource::tone(0.5),
            100,
            100,
            0.0,
        );
        mixer.play_se("hit", clip(1000, 0.25, 1000), 100, 100);
        close(frame(&mut mixer), 0.75);
    }

    #[test]
    fn mixer_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Mixer>();
    }
}
