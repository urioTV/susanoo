//! Audio for RGSS games, in Rust.
//!
//! Replaces mkxp-z's OpenAL / SDL_sound / libvorbis / FluidSynth stack:
//!
//! * [`source`] — the contract every decoder and the mixer share: a
//!   [`Source`](source::Source) yields interleaved stereo `f32` frames;
//! * [`decode`] — opens a file's bytes as a source (OGG Vorbis with RPG Maker
//!   loop tags, MP3, WAV, MIDI through a SoundFont);
//! * [`mixer`] — RGSS semantics: BGM tracks, BGS, ME (which ducks the BGM)
//!   and a pool of SE voices, with fades and pitch.
//!
//! Nothing here touches a device or a file system. The engine hands over a
//! file's bytes; the host pulls mixed frames from [`mixer::Mixer::render`]
//! inside its audio callback.

pub mod decode;
pub mod mixer;
pub mod source;
