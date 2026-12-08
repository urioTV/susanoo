//! Theora video: decoding through `theora-rs` and conversion to RGBA8.

use theora_rs::{
    DecoderContext, ImgPlaneRef, Info, OggPacket, PixelFmt, YCbCrRef, th_decode_packetin,
    th_decode_ycbcr_ref,
};

use crate::MovieError;

/// Whether `data` is one of the three Theora header packets (`0x80`..`0x82`
/// followed by `"theora"`). Data packets never start with a set high bit.
pub(crate) fn is_header(data: &[u8]) -> bool {
    data.len() >= 7 && data[0] & 0x80 != 0 && &data[1..7] == b"theora"
}

/// A Theora decoder positioned after its headers.
pub(crate) struct Theora {
    dec: DecoderContext,
    info: Info,
    /// Frames decoded so far. Every Theora data packet is one frame slot,
    /// including zero-byte duplicate packets.
    frames: u64,
    packetno: i64,
}

impl Theora {
    /// Builds a decoder from parsed headers, rejecting streams we cannot
    /// present (unknown chroma layout, zero frame rate, empty picture).
    pub(crate) fn new(info: Info, dec: DecoderContext) -> Result<Self, MovieError> {
        if info.pixel_fmt == PixelFmt::Reserved {
            return Err(MovieError::Unsupported(
                "Theora chroma layout is reserved".into(),
            ));
        }
        if info.fps_numerator == 0 || info.fps_denominator == 0 {
            return Err(MovieError::Malformed("Theora frame rate is zero".into()));
        }
        if info.pic_width == 0 || info.pic_height == 0 {
            return Err(MovieError::Malformed("Theora picture is empty".into()));
        }
        Ok(Self {
            dec,
            info,
            frames: 0,
            packetno: 0,
        })
    }

    pub(crate) fn width(&self) -> u32 {
        self.info.pic_width
    }

    pub(crate) fn height(&self) -> u32 {
        self.info.pic_height
    }

    pub(crate) fn fps_num(&self) -> u32 {
        self.info.fps_numerator
    }

    pub(crate) fn fps_den(&self) -> u32 {
        self.info.fps_denominator
    }

    /// Decodes one data packet and writes its picture as RGBA8 into `out`
    /// (`width * height * 4` bytes, row-major, top row first). Returns the
    /// presentation time of the frame in milliseconds.
    pub(crate) fn decode_into(
        &mut self,
        data: Vec<u8>,
        granulepos: i64,
        out: &mut [u8],
    ) -> Result<u64, MovieError> {
        let op = OggPacket {
            packet: data,
            b_o_s: false,
            e_o_s: false,
            granulepos,
            packetno: self.packetno,
        };
        self.packetno += 1;
        th_decode_packetin(&mut self.dec, &op)
            .map_err(|e| MovieError::Malformed(format!("Theora frame: {e:?}")))?;
        let planes = th_decode_ycbcr_ref(&self.dec)
            .map_err(|e| MovieError::Malformed(format!("Theora picture: {e:?}")))?;
        write_rgba(&planes, &self.info, out)?;

        let playms = self.frames * 1000 * u64::from(self.info.fps_denominator)
            / u64::from(self.info.fps_numerator);
        self.frames += 1;
        Ok(playms)
    }
}

/// Converts the cropped picture region of `planes` to RGBA8.
///
/// Uses the fixed-point BT.601 limited-range formulas from the `dumpvid`-style
/// helper in the theora-rs test suite. ffmpeg's swscale conversion of the same
/// frames is within 49 dB PSNR (worst frame), see the ignored test.
/// The decoder's planes are top-down and `pic_x`/`pic_y` are relative to the
/// top-left corner.
fn write_rgba(planes: &YCbCrRef<'_>, info: &Info, out: &mut [u8]) -> Result<(), MovieError> {
    let (hdec, vdec) = match info.pixel_fmt {
        PixelFmt::Pf444 => (0, 0),
        PixelFmt::Pf422 => (1, 0),
        PixelFmt::Pf420 => (1, 1),
        PixelFmt::Reserved => {
            return Err(MovieError::Unsupported(
                "Theora chroma layout is reserved".into(),
            ));
        }
    };
    let w = info.pic_width as usize;
    let h = info.pic_height as usize;
    let x0 = info.pic_x as usize;
    let y0 = info.pic_y as usize;
    if out.len() < w * h * 4 {
        return Err(MovieError::BufferTooSmall { needed: w * h * 4 });
    }
    for y in 0..h {
        for x in 0..w {
            let sy = sample(&planes[0], x0 + x, y0 + y)?;
            let cb = sample(&planes[1], (x0 + x) >> hdec, (y0 + y) >> vdec)?;
            let cr = sample(&planes[2], (x0 + x) >> hdec, (y0 + y) >> vdec)?;
            let (r, g, b) = ycbcr_to_rgb(sy, cb, cr);
            let o = (y * w + x) * 4;
            out[o..o + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    Ok(())
}

fn sample(plane: &ImgPlaneRef<'_>, x: usize, y: usize) -> Result<u8, MovieError> {
    let idx = plane.data_offset as isize + y as isize * plane.stride as isize + x as isize;
    usize::try_from(idx)
        .ok()
        .and_then(|i| plane.data.get(i).copied())
        .ok_or_else(|| MovieError::Malformed("Theora plane sample outside its buffer".into()))
}

/// BT.601 limited-range YCbCr to RGB, integer arithmetic.
fn ycbcr_to_rgb(y: u8, cb: u8, cr: u8) -> (u8, u8, u8) {
    let (y, cb, cr) = (i64::from(y), i64::from(cb), i64::from(cr));
    let r = (1_904_000 * y + 2_609_823 * cr - 363_703_744) / 1_635_200;
    let g = (3_827_562 * y - 1_287_801 * cb - 2_672_387 * cr + 447_306_710) / 3_287_200;
    let b = (952_000 * y + 1_649_289 * cb - 225_932_192) / 817_600;
    (clamp(r), clamp(g), clamp(b))
}

fn clamp(v: i64) -> u8 {
    v.clamp(0, 255) as u8
}
