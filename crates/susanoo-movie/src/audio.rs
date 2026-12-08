//! Vorbis audio: decoding through Symphonia's Vorbis codec.
//!
//! `susanoo-audio` decodes game audio to stereo for the mixer. Movie audio
//! keeps the stream's channel count and rate, as theoraplay did, so the host
//! can open its output at the right format. Symphonia's decoder is used
//! directly for that reason.

use symphonia_codec_vorbis::VorbisDecoder;
use symphonia_core::{
    audio::{AudioBufferRef, SampleBuffer},
    codecs::{CODEC_TYPE_VORBIS, CodecParameters, Decoder, DecoderOptions},
    formats::Packet,
};

use crate::MovieError;

/// Channel count and sample rate read from a Vorbis identification header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VorbisIdent {
    pub(crate) channels: u8,
    pub(crate) rate: u32,
}

/// Whether `data` is a Vorbis header packet (type byte then `"vorbis"`).
pub(crate) fn is_header(data: &[u8]) -> bool {
    data.len() >= 7 && data[0] & 1 == 1 && &data[1..7] == b"vorbis"
}

/// Parses the 30-byte identification header.
pub(crate) fn parse_ident(data: &[u8]) -> Result<VorbisIdent, MovieError> {
    if data.len() < 30 || data[0] != 1 || &data[1..7] != b"vorbis" {
        return Err(MovieError::Malformed("Vorbis identification header".into()));
    }
    let version = u32::from_le_bytes([data[7], data[8], data[9], data[10]]);
    if version != 0 {
        return Err(MovieError::Unsupported(format!("Vorbis version {version}")));
    }
    let channels = data[11];
    let rate = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
    if channels == 0 || rate == 0 {
        return Err(MovieError::Malformed(
            "Vorbis channel count or rate is zero".into(),
        ));
    }
    Ok(VorbisIdent { channels, rate })
}

/// A Vorbis decoder fed with the three header packets.
pub(crate) struct Vorbis {
    dec: VorbisDecoder,
    ident: VorbisIdent,
    /// Frames (per channel) produced so far; drives the presentation time.
    frames: u64,
    ts: u64,
}

impl Vorbis {
    /// Builds the decoder from the identification and setup headers. The
    /// comment header is not needed for decoding.
    pub(crate) fn new(ident_packet: &[u8], setup_packet: &[u8]) -> Result<Self, MovieError> {
        let ident = parse_ident(ident_packet)?;
        // Symphonia reads `extra_data` as identification followed by setup,
        // the layout its Ogg Vorbis mapper produces.
        let mut extra = Vec::with_capacity(ident_packet.len() + setup_packet.len());
        extra.extend_from_slice(ident_packet);
        extra.extend_from_slice(setup_packet);

        let mut params = CodecParameters::new();
        params
            .for_codec(CODEC_TYPE_VORBIS)
            .with_sample_rate(ident.rate)
            .with_extra_data(extra.into_boxed_slice());
        let dec = VorbisDecoder::try_new(&params, &DecoderOptions::default())
            .map_err(|e| MovieError::Malformed(format!("Vorbis setup: {e}")))?;
        Ok(Self {
            dec,
            ident,
            frames: 0,
            ts: 0,
        })
    }

    pub(crate) fn channels(&self) -> u8 {
        self.ident.channels
    }

    pub(crate) fn rate(&self) -> u32 {
        self.ident.rate
    }

    /// Decodes one audio packet into interleaved `f32` samples, appended to
    /// `out`. Returns the presentation time of its first frame in
    /// milliseconds and the number of frames it produced.
    pub(crate) fn decode(
        &mut self,
        data: &[u8],
        out: &mut Vec<f32>,
    ) -> Result<(u64, usize), MovieError> {
        let packet = Packet::new_from_slice(0, self.ts, 0, data);
        let buf = self
            .dec
            .decode(&packet)
            .map_err(|e| MovieError::Malformed(format!("Vorbis packet: {e}")))?;
        let frames = buf.frames();
        let playms = self.frames * 1000 / u64::from(self.ident.rate);
        if frames > 0 {
            interleave_f32(&buf, self.ident.channels as usize, out)?;
        }
        self.frames += frames as u64;
        self.ts += frames as u64;
        Ok((playms, frames))
    }
}

/// Copies `buf` into `out` as interleaved `f32`, checking the channel count
/// against the identification header.
fn interleave_f32(
    buf: &AudioBufferRef<'_>,
    channels: usize,
    out: &mut Vec<f32>,
) -> Result<(), MovieError> {
    if buf.spec().channels.count() != channels {
        return Err(MovieError::Malformed(
            "Vorbis decoder channel count differs from the header".into(),
        ));
    }
    let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, *buf.spec());
    sb.copy_interleaved_ref(buf.clone());
    out.extend_from_slice(sb.samples());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ident_header_fields() {
        let mut p = vec![1u8];
        p.extend_from_slice(b"vorbis");
        p.extend_from_slice(&0u32.to_le_bytes());
        p.push(2);
        p.extend_from_slice(&44100u32.to_le_bytes());
        p.resize(30, 0);
        let ident = parse_ident(&p).expect("ident");
        assert_eq!(
            ident,
            VorbisIdent {
                channels: 2,
                rate: 44100
            }
        );
    }

    #[test]
    fn rejects_short_or_wrong_ident() {
        assert!(parse_ident(&[1, b'v', b'o']).is_err());
        let mut p = vec![3u8];
        p.extend_from_slice(b"vorbis");
        p.resize(30, 0);
        assert!(parse_ident(&p).is_err());
    }
}
