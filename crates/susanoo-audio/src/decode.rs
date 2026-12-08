//! Audio decoders backed by Symphonia and RustySynth.

use crate::source::{CHANNELS, Pcm, Source};
use std::{
    collections::{HashMap, VecDeque},
    io::Cursor,
    sync::Arc,
};
use symphonia::core::{
    audio::{AudioBufferRef, SampleBuffer},
    codecs::{Decoder, DecoderOptions},
    errors::Error as SymphoniaError,
    formats::FormatOptions,
    formats::{FormatReader, SeekMode, SeekTo},
    io::{MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
    probe::Hint,
    units::Time,
};

pub use rustysynth::SoundFont;

/// Failures encountered while opening or decoding an audio file.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    /// No supported decoder recognized the data.
    #[error("unknown or unsupported audio format")]
    UnknownFormat,
    /// The file was recognized but is malformed or could not be decoded.
    #[error("malformed audio: {0}")]
    Malformed(String),
    /// MIDI rendering requires a SoundFont.
    #[error("MIDI decoding requires a SoundFont")]
    NoSoundFont,
}

/// Configuration for MIDI decoding.
#[derive(Clone, Default)]
pub struct MidiSettings {
    /// SoundFont used to render MIDI files.
    pub soundfont: Option<Arc<SoundFont>>,
}

/// Parses a SoundFont from its bytes.
pub fn load_soundfont(bytes: &[u8]) -> Result<Arc<SoundFont>, DecodeError> {
    rustysynth::SoundFont::new(&mut Cursor::new(bytes))
        .map(Arc::new)
        .map_err(|e| DecodeError::Malformed(e.to_string()))
}

/// Opens audio bytes as a source. Decoding is performed as frames are requested.
pub fn open(
    bytes: Vec<u8>,
    ext_hint: Option<&str>,
    looping: bool,
    midi: &MidiSettings,
) -> Result<Box<dyn Source>, DecodeError> {
    if bytes.starts_with(b"MThd") {
        let soundfont = midi.soundfont.as_ref().ok_or(DecodeError::NoSoundFont)?;
        let mut cursor = Cursor::new(bytes);
        let file = if looping {
            rustysynth::MidiFile::new_with_loop_type(
                &mut cursor,
                rustysynth::MidiFileLoopType::RpgMaker,
            )
        } else {
            rustysynth::MidiFile::new(&mut cursor)
        }
        .map_err(|e| DecodeError::Malformed(e.to_string()))?;
        let file = Arc::new(file);
        let synth =
            rustysynth::Synthesizer::new(soundfont, &rustysynth::SynthesizerSettings::new(44100))
                .map_err(|e| DecodeError::Malformed(e.to_string()))?;
        let mut seq = rustysynth::MidiFileSequencer::new(synth);
        seq.play(&file, looping);
        return Ok(Box::new(MidiSource {
            sequencer: seq,
            frame: 0,
            left: vec![0.0; MIDI_CHUNK],
            right: vec![0.0; MIDI_CHUNK],
        }));
    }
    let stream = MediaSourceStream::new(
        Box::new(Cursor::new(bytes)),
        MediaSourceStreamOptions::default(),
    );
    let mut hint = Hint::new();
    if let Some(ext) = ext_hint {
        hint.with_extension(ext);
    }
    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let mut loop_start = None;
    let mut loop_length = None;
    if let Some(metadata) = probed.metadata.get()
        && let Some(revision) = metadata.current()
    {
        read_loop_tags(revision.tags(), &mut loop_start, &mut loop_length);
    }
    let mut format = probed.format;
    if let Some(metadata) = format.metadata().current() {
        read_loop_tags(metadata.tags(), &mut loop_start, &mut loop_length);
    }
    let track = format.default_track().ok_or(DecodeError::UnknownFormat)?;
    let track_id = track.id;
    let time_base = track.codec_params.time_base;
    let decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let rate = track
        .codec_params
        .sample_rate
        .ok_or(DecodeError::UnknownFormat)?;
    let (loop_start, loop_end) = match (loop_start, loop_length) {
        (Some(start), Some(length)) if start > 0 && length > 0 => {
            (Some(start), Some(start.saturating_add(length)))
        }
        _ => (None, None),
    };
    Ok(Box::new(SymphoniaSource {
        format,
        decoder,
        track_id,
        rate,
        time_base,
        looping,
        queue: VecDeque::new(),
        frame: 0,
        eof: false,
        loop_start,
        loop_end,
        resync: false,
    }))
}

/// Decodes an entire file into interleaved stereo samples.
pub fn decode_all(
    bytes: Vec<u8>,
    ext_hint: Option<&str>,
    midi: &MidiSettings,
) -> Result<Pcm, DecodeError> {
    let source = open(bytes, ext_hint, false, midi)?;
    let rate = source.sample_rate();
    let mut source = source;
    let mut samples = Vec::new();
    let mut buf = [0.0f32; 2048];
    loop {
        let n = source.read(&mut buf);
        if n == 0 {
            break;
        }
        samples.extend_from_slice(&buf[..n * CHANNELS]);
    }
    Ok(Pcm { rate, samples })
}

fn read_loop_tags(
    tags: &[symphonia::core::meta::Tag],
    start: &mut Option<u64>,
    length: &mut Option<u64>,
) {
    for tag in tags {
        let value = tag.value.to_string().parse::<u64>().ok();
        match tag.key.to_ascii_uppercase().as_str() {
            "LOOPSTART" => *start = value,
            "LOOPLENGTH" => *length = value,
            _ => {}
        }
    }
}

fn convert_stereo(audio: AudioBufferRef<'_>, output: &mut VecDeque<[f32; 2]>) {
    let spec = *audio.spec();
    let channels = spec.channels.count();
    let mut converted = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
    converted.copy_interleaved_ref(audio);
    let data = converted.samples();
    for frame in data.chunks_exact(channels) {
        let left = if channels > 2 {
            (frame[0] + frame[2..].iter().step_by(2).sum::<f32>() / channels as f32)
                .clamp(-1.0, 1.0)
        } else {
            frame[0]
        };
        let right = if channels == 1 {
            left
        } else if channels > 2 {
            (frame[1] + frame[3..].iter().step_by(2).sum::<f32>() / channels as f32)
                .clamp(-1.0, 1.0)
        } else {
            frame[1]
        };
        output.push_back([left.clamp(-1.0, 1.0), right.clamp(-1.0, 1.0)]);
    }
}

struct SymphoniaSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    rate: u32,
    time_base: Option<symphonia::core::units::TimeBase>,
    looping: bool,
    queue: VecDeque<[f32; 2]>,
    frame: u64,
    eof: bool,
    loop_start: Option<u64>,
    loop_end: Option<u64>,
    /// After a seek: `frame` is set from the first decoded packet's timestamp,
    /// because a decoder that was just reset (Vorbis) yields fewer frames for
    /// its first packets than the seek position suggests. Counting from the
    /// seek target instead drifted, and the loop end was missed.
    resync: bool,
}
impl SymphoniaSource {
    /// A packet timestamp as a frame index at the source rate.
    fn ts_to_frame(&self, ts: u64) -> u64 {
        match self.time_base {
            Some(base) => {
                let time = base.calc_time(ts);
                ((time.seconds as f64 + time.frac) * f64::from(self.rate)).round() as u64
            }
            None => ts,
        }
    }

    fn fill(&mut self) -> Result<(), DecodeError> {
        while self.queue.is_empty() && !self.eof {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.eof = true;
                    break;
                }
                Err(e) => return Err(DecodeError::Malformed(e.to_string())),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let packet_frame = self.ts_to_frame(packet.ts());
            match self.decoder.decode(&packet) {
                Ok(audio) => {
                    if audio.frames() == 0 {
                        continue;
                    }
                    if self.resync && self.queue.is_empty() {
                        self.frame = packet_frame;
                        self.resync = false;
                    }
                    convert_stereo(audio, &mut self.queue);
                }
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(DecodeError::Malformed(e.to_string())),
            }
        }
        Ok(())
    }
    fn reset_at(&mut self, frame: u64) {
        // Land a little early: a reset Vorbis decoder needs a packet or two
        // before it yields frames, and those are discarded up to `frame`.
        let preroll = u64::from(self.rate / 10);
        let t = Time::from(seconds(frame.saturating_sub(preroll), self.rate));
        if let Ok(seeked) = self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time: t,
                track_id: Some(self.track_id),
            },
        ) {
            self.decoder.reset();
            self.queue.clear();
            self.eof = false;
            // Provisional until the first packet tells the truth (see `resync`).
            self.frame = self.ts_to_frame(seeked.actual_ts);
            self.resync = true;
            self.discard_until(frame);
        }
    }
    fn discard_until(&mut self, target: u64) {
        while self.frame < target {
            if self.fill().is_err() || self.queue.pop_front().is_none() {
                break;
            }
            self.frame += 1;
        }
    }
}
fn seconds(frame: u64, rate: u32) -> f64 {
    frame as f64 / f64::from(rate)
}
impl Source for SymphoniaSource {
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn read(&mut self, out: &mut [f32]) -> usize {
        let want = out.len() / 2;
        let mut written = 0;
        while written < want {
            if self.looping && self.loop_end.is_some_and(|end| self.frame >= end) {
                self.queue.clear();
                self.reset_at(self.loop_start.unwrap_or(0));
            }
            if self.fill().is_err() {
                break;
            }
            if self.queue.is_empty() {
                if self.looping {
                    // Like mkxp-z: the end of the file also wraps to the loop start.
                    self.reset_at(self.loop_start.unwrap_or(0));
                    if self.fill().is_err() || self.queue.is_empty() {
                        break;
                    }
                } else {
                    break;
                }
            }
            let pair = self.queue.pop_front().unwrap_or([0.0, 0.0]);
            out[written * 2] = pair[0];
            out[written * 2 + 1] = pair[1];
            written += 1;
            self.frame += 1;
            if self.looping && self.loop_end.is_some_and(|end| self.frame >= end) {
                self.queue.clear();
                self.reset_at(self.loop_start.unwrap_or(0));
            }
        }
        written
    }
    fn seek(&mut self, seconds: f64) {
        let target = (seconds.max(0.0) * f64::from(self.rate)) as u64;
        self.reset_at(target);
    }
    fn position(&self) -> f64 {
        seconds(self.frame, self.rate)
    }
}

/// Frames rendered per synthesizer call.
const MIDI_CHUNK: usize = 1024;

struct MidiSource {
    sequencer: rustysynth::MidiFileSequencer,
    frame: u64,
    /// Scratch buffers, kept so reading inside the audio callback does not allocate.
    left: Vec<f32>,
    right: Vec<f32>,
}
impl Source for MidiSource {
    fn sample_rate(&self) -> u32 {
        44100
    }
    fn read(&mut self, out: &mut [f32]) -> usize {
        let mut done = 0;
        let wanted = out.len() / 2;
        while done < wanted && !self.sequencer.end_of_sequence() {
            let n = (wanted - done).min(MIDI_CHUNK);
            let (left, right) = (&mut self.left[..n], &mut self.right[..n]);
            self.sequencer.render(left, right);
            for i in 0..n {
                out[(done + i) * 2] = left[i].clamp(-1.0, 1.0);
                out[(done + i) * 2 + 1] = right[i].clamp(-1.0, 1.0);
            }
            done += n;
            self.frame += n as u64;
        }
        done
    }
    fn seek(&mut self, _seconds: f64) { /* MIDI sequencer has no public seek; playback remains at current position. */
    }
    fn position(&self) -> f64 {
        seconds(self.frame, 44100)
    }
}

/// Byte-bounded least-recently-used cache of decoded clips.
pub struct PcmCache {
    budget: usize,
    used: usize,
    entries: HashMap<String, (Arc<Pcm>, u64)>,
    tick: u64,
}
impl Default for PcmCache {
    fn default() -> Self {
        Self::new(10 * 1024 * 1024)
    }
}

impl PcmCache {
    /// Creates a cache with the specified byte budget.
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget: budget_bytes,
            used: 0,
            entries: HashMap::new(),
            tick: 0,
        }
    }
    /// Retrieves a clip and marks it recently used.
    pub fn get(&mut self, key: &str) -> Option<Arc<Pcm>> {
        self.tick = self.tick.wrapping_add(1);
        self.entries.get_mut(key).map(|(pcm, age)| {
            *age = self.tick;
            Arc::clone(pcm)
        })
    }
    /// Inserts a clip, evicting least-recently-used entries to satisfy the budget.
    pub fn insert(&mut self, key: &str, pcm: Arc<Pcm>) {
        if let Some((old, _)) = self.entries.remove(key) {
            self.used = self.used.saturating_sub(old.bytes());
        }
        let size = pcm.bytes();
        self.used = self.used.saturating_add(size);
        self.tick = self.tick.wrapping_add(1);
        self.entries.insert(key.to_owned(), (pcm, self.tick));
        while self.entries.len() > 1 && self.used > self.budget {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, age))| *age)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                if let Some((v, _)) = self.entries.remove(&k) {
                    self.used = self.used.saturating_sub(v.bytes());
                }
            } else {
                break;
            }
        }
    }
}
