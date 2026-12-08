//! Ogg Theora + Vorbis movie decoding in pure Rust.
//!
//! This crate replaces the theoraplay / libtheora / libvorbis stack behind
//! `Graphics.play_movie`. A [`Movie`] reads an Ogg container, decodes the
//! first Theora video stream and the first Vorbis audio stream, and hands
//! them out on demand:
//!
//! * video as RGBA8 (`width * height * 4` bytes, top row first) with a
//!   presentation time in milliseconds, see [`Movie::next_video_frame`];
//! * audio as interleaved `f32` with a presentation time, see
//!   [`Movie::next_audio`] and [`Movie::next_audio_packet`].
//!
//! Both streams share one container, so asking for one kind of data queues
//! the other kind's compressed packets until they are asked for. Queued data
//! is compressed, so memory stays near the size of the file.
//!
//! Stack: the Theora decoder needs at least 2 MiB of stack on the thread that
//! calls into it (release builds use about 1 MiB; debug builds more). Run
//! movie decoding on a thread created with a larger stack if in doubt.
//!
//! Chroma: 4:2:0, 4:2:2 and 4:4:4 are decoded. Theoraplay accepted 4:2:0
//! only; the mkxp-z patch stops decoding on anything else.
//!
//! Errors are values; nothing here panics on malformed input. Streams this
//! crate does not decode (no Theora, a reserved chroma layout, another audio
//! codec) give [`MovieError::Unsupported`]; damaged data gives
//! [`MovieError::Malformed`].

use std::collections::VecDeque;
use std::io::{self, Cursor, Read, Seek};

use ogg::reading::PacketReader;
use theora_rs::{HeaderParser, OggPacket};

mod audio;
mod video;

use audio::Vorbis;
use video::Theora;

/// Everything that can go wrong opening or decoding a movie.
#[derive(Debug, thiserror::Error)]
pub enum MovieError {
    /// The container or a codec stream is damaged.
    #[error("malformed movie: {0}")]
    Malformed(String),
    /// The movie is valid but uses something this crate does not decode.
    #[error("unsupported movie: {0}")]
    Unsupported(String),
    /// The caller's output buffer cannot hold one unit of output.
    #[error("output buffer too small, need {needed} elements")]
    BufferTooSmall {
        /// Bytes (video) or samples (audio) the call needs at least.
        needed: usize,
    },
    /// Reading the input failed.
    #[error("read error: {0}")]
    Io(#[from] io::Error),
}

/// Stream metadata, known once [`Movie::open`] returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MovieInfo {
    /// Picture width in pixels (the display region, not the coded frame).
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
    /// Frame rate numerator (frames per `fps_den` seconds).
    pub fps_num: u32,
    /// Frame rate denominator.
    pub fps_den: u32,
    /// Whether a Theora video stream was found.
    pub has_video: bool,
    /// Whether a Vorbis audio stream was found.
    pub has_audio: bool,
    /// Audio channel count (0 without audio).
    pub audio_channels: u8,
    /// Audio sample rate in Hz (0 without audio).
    pub audio_rate: u32,
}

/// One decoded audio packet, all of its frames.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioPacket {
    /// Presentation time of the first frame, in milliseconds.
    pub playms: u64,
    /// Frames (samples per channel) in `samples`.
    pub frames: usize,
    /// Interleaved samples: `frames * channels` values.
    pub samples: Vec<f32>,
}

/// The part of the decoded audio written into a caller's buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioChunk {
    /// Presentation time of the chunk's first frame, in milliseconds.
    pub playms: u64,
    /// Frames written into the caller's buffer.
    pub frames: usize,
}

/// A compressed packet waiting to be decoded.
struct Queued {
    data: Vec<u8>,
    granulepos: i64,
}

/// Input to a movie: any readable, seekable, sendable source.
pub trait MovieInput: Read + Seek + Send {}
impl<T: Read + Seek + Send> MovieInput for T {}

/// An open movie.
pub struct Movie {
    reader: PacketReader<Box<dyn MovieInput>>,
    info: MovieInfo,
    video: Option<Theora>,
    audio: Option<Vorbis>,
    video_serial: Option<u32>,
    audio_serial: Option<u32>,
    video_q: VecDeque<Queued>,
    audio_q: VecDeque<Queued>,
    /// Decoded audio not yet handed out, interleaved.
    audio_pending: Vec<f32>,
    /// Frames of `audio_pending` already handed out.
    audio_pending_pos: usize,
    /// Frames of audio handed out so far; gives the presentation time.
    audio_out_frames: u64,
    eof: bool,
}

impl Movie {
    /// Opens a movie from a reader. The reader is consumed as the movie is
    /// played.
    pub fn open<R: MovieInput + 'static>(reader: R) -> Result<Self, MovieError> {
        let boxed: Box<dyn MovieInput> = Box::new(reader);
        let mut movie = Movie {
            reader: PacketReader::new(boxed),
            info: MovieInfo {
                width: 0,
                height: 0,
                fps_num: 0,
                fps_den: 0,
                has_video: false,
                has_audio: false,
                audio_channels: 0,
                audio_rate: 0,
            },
            video: None,
            audio: None,
            video_serial: None,
            audio_serial: None,
            video_q: VecDeque::new(),
            audio_q: VecDeque::new(),
            audio_pending: Vec::new(),
            audio_pending_pos: 0,
            audio_out_frames: 0,
            eof: false,
        };
        movie.read_headers()?;
        Ok(movie)
    }

    /// Opens a movie held in memory.
    pub fn open_bytes(bytes: Vec<u8>) -> Result<Self, MovieError> {
        Self::open(Cursor::new(bytes))
    }

    /// Stream metadata.
    pub fn info(&self) -> MovieInfo {
        self.info
    }

    /// Decodes the next video frame into `rgba` and returns its presentation
    /// time in milliseconds, or `None` at the end of the video (or when the
    /// movie has no video).
    ///
    /// `rgba` must hold at least `width * height * 4` bytes.
    pub fn next_video_frame(&mut self, rgba: &mut [u8]) -> Result<Option<u64>, MovieError> {
        if self.video.is_none() {
            return Ok(None);
        }
        let needed = (self.info.width as usize) * (self.info.height as usize) * 4;
        if rgba.len() < needed {
            return Err(MovieError::BufferTooSmall { needed });
        }
        loop {
            if let Some(q) = self.video_q.pop_front() {
                let video = self.video.as_mut().expect("checked above");
                return video.decode_into(q.data, q.granulepos, rgba).map(Some);
            }
            if !self.read_packet()? {
                return Ok(None);
            }
        }
    }

    /// Returns the next audio packet with all of its frames. Audio already
    /// partly handed out by [`Movie::next_audio`] comes back first. Returns
    /// `None` at the end of the audio or when there is no audio.
    pub fn next_audio_packet(&mut self) -> Result<Option<AudioPacket>, MovieError> {
        if self.audio.is_none() {
            return Ok(None);
        }
        if self.audio_pending_pos >= self.pending_frames() && !self.fill_audio()? {
            return Ok(None);
        }
        let ch = self.info.audio_channels as usize;
        let start = self.audio_pending_pos * ch;
        let samples = self.audio_pending[start..].to_vec();
        let frames = samples.len() / ch;
        let playms = self.audio_playms(self.audio_out_frames);
        self.audio_out_frames += frames as u64;
        self.audio_pending.clear();
        self.audio_pending_pos = 0;
        Ok(Some(AudioPacket {
            playms,
            frames,
            samples,
        }))
    }

    /// Writes as many decoded audio frames as fit into `out` (interleaved
    /// `f32`, `channels` values per frame). Returns `None` at the end of the
    /// audio or when there is no audio. Each call continues where the last
    /// one stopped, so a small buffer never drops samples.
    pub fn next_audio(&mut self, out: &mut [f32]) -> Result<Option<AudioChunk>, MovieError> {
        if self.audio.is_none() {
            return Ok(None);
        }
        let ch = self.info.audio_channels as usize;
        if out.len() < ch {
            return Err(MovieError::BufferTooSmall { needed: ch });
        }
        if self.audio_pending_pos >= self.pending_frames() && !self.fill_audio()? {
            return Ok(None);
        }
        let avail = self.pending_frames() - self.audio_pending_pos;
        let frames = avail.min(out.len() / ch);
        let src = self.audio_pending_pos * ch;
        out[..frames * ch].copy_from_slice(&self.audio_pending[src..src + frames * ch]);
        self.audio_pending_pos += frames;
        let playms = self.audio_playms(self.audio_out_frames);
        self.audio_out_frames += frames as u64;
        Ok(Some(AudioChunk { playms, frames }))
    }

    fn pending_frames(&self) -> usize {
        match self.info.audio_channels {
            0 => 0,
            ch => self.audio_pending.len() / ch as usize,
        }
    }

    fn audio_playms(&self, frames: u64) -> u64 {
        if self.info.audio_rate == 0 {
            return 0;
        }
        frames * 1000 / u64::from(self.info.audio_rate)
    }

    /// Decodes audio packets until one yields frames. Returns `false` at the
    /// end of the audio, with nothing pending.
    fn fill_audio(&mut self) -> Result<bool, MovieError> {
        self.audio_pending.clear();
        self.audio_pending_pos = 0;
        loop {
            let Some(q) = self.audio_q.pop_front() else {
                if !self.read_packet()? {
                    return Ok(false);
                }
                continue;
            };
            let audio = self.audio.as_mut().expect("audio queue implies audio");
            let (_, frames) = audio.decode(&q.data, &mut self.audio_pending)?;
            if frames > 0 {
                return Ok(true);
            }
        }
    }

    /// Reads the headers of the streams announced at the start of the
    /// container and builds their decoders. Ogg requires every
    /// beginning-of-stream page before any other page, so the set of streams
    /// is final once a non-BOS packet has arrived and every identified stream
    /// has its headers. Data packets read on the way are queued, not dropped.
    fn read_headers(&mut self) -> Result<(), MovieError> {
        let mut theora_serial: Option<u32> = None;
        let mut vorbis_serial: Option<u32> = None;
        let mut theora_count: i64 = 0;
        let mut theora_parser = HeaderParser::new();
        let mut theora_ready = false;
        let mut vorbis_headers: Vec<Vec<u8>> = Vec::new();

        loop {
            let Some(pkt) = self.reader.read_packet().map_err(ogg_error)? else {
                self.eof = true;
                break;
            };
            let serial = pkt.stream_serial();
            let bos = pkt.first_in_stream();
            let granulepos = pkt.absgp_page() as i64;
            let data = pkt.data;

            if bos {
                if video::is_header(&data) && theora_serial.is_none() {
                    theora_serial = Some(serial);
                    self.video_serial = Some(serial);
                } else if audio::is_header(&data) && vorbis_serial.is_none() {
                    vorbis_serial = Some(serial);
                    self.audio_serial = Some(serial);
                }
            }

            if Some(serial) == theora_serial {
                if theora_ready {
                    self.video_q.push_back(Queued { data, granulepos });
                } else if video::is_header(&data) {
                    let op = OggPacket {
                        packet: data,
                        b_o_s: bos,
                        e_o_s: false,
                        granulepos,
                        packetno: theora_count,
                    };
                    theora_count += 1;
                    // The parser's own status is not used: its `remaining`
                    // count does not reach zero after the last header, so
                    // readiness is the setup header being parsed.
                    theora_parser
                        .push(&op)
                        .map_err(|e| MovieError::Malformed(format!("Theora header: {e:?}")))?;
                    theora_ready = theora_parser.is_ready();
                } else {
                    return Err(MovieError::Malformed(
                        "Theora stream ended its headers early".into(),
                    ));
                }
            } else if Some(serial) == vorbis_serial {
                if vorbis_headers.len() < 3 {
                    if !audio::is_header(&data) {
                        return Err(MovieError::Malformed(
                            "Vorbis stream ended its headers early".into(),
                        ));
                    }
                    vorbis_headers.push(data);
                } else {
                    self.audio_q.push_back(Queued { data, granulepos });
                }
            }
            // Packets of streams this crate does not decode are dropped.

            let theora_done = theora_serial.is_none() || theora_ready;
            let vorbis_done = vorbis_serial.is_none() || vorbis_headers.len() >= 3;
            if !bos && theora_done && vorbis_done && (theora_ready || vorbis_done) {
                break;
            }
        }

        if theora_ready {
            let info = theora_parser.info.clone();
            let dec = theora_parser
                .decoder()
                .map_err(|e| MovieError::Malformed(format!("Theora decoder: {e:?}")))?;
            let video = Theora::new(info, dec)?;
            self.info.width = video.width();
            self.info.height = video.height();
            self.info.fps_num = video.fps_num();
            self.info.fps_den = video.fps_den();
            self.info.has_video = true;
            self.video = Some(video);
        }
        if vorbis_headers.len() >= 3 {
            let audio = Vorbis::new(&vorbis_headers[0], &vorbis_headers[2])?;
            self.info.has_audio = true;
            self.info.audio_channels = audio.channels();
            self.info.audio_rate = audio.rate();
            self.audio = Some(audio);
        }
        if !self.info.has_video {
            return Err(MovieError::Unsupported(
                "no Theora video stream (only Ogg Theora is supported)".into(),
            ));
        }
        Ok(())
    }

    /// Reads one packet from the container and queues it for its stream.
    /// Returns `false` at the end of the container.
    fn read_packet(&mut self) -> Result<bool, MovieError> {
        if self.eof {
            return Ok(false);
        }
        let Some(pkt) = self.reader.read_packet().map_err(ogg_error)? else {
            self.eof = true;
            return Ok(false);
        };
        let serial = pkt.stream_serial();
        let granulepos = pkt.absgp_page() as i64;
        if Some(serial) == self.video_serial {
            self.video_q.push_back(Queued {
                data: pkt.data,
                granulepos,
            });
        } else if Some(serial) == self.audio_serial {
            self.audio_q.push_back(Queued {
                data: pkt.data,
                granulepos,
            });
        }
        Ok(true)
    }
}

/// Maps a container read error to [`MovieError::Malformed`].
fn ogg_error<E: std::fmt::Debug>(e: E) -> MovieError {
    MovieError::Malformed(format!("Ogg container: {e:?}"))
}
