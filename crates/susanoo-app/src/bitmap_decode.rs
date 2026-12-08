//! Image loading for Bitmap, including composited GIF frames. No decoder or
//! animation pixel allocation remains on the C++ side.
use image::{AnimationDecoder, ImageDecoder};
use std::io::Cursor;

pub struct Decoded {
    pub size: [i32; 2],
    pub frames: Vec<Vec<u8>>,
    pub fps: f32,
    pub looping: bool,
}

pub fn decode(bytes: &[u8], fallback_fps: f32) -> Result<Decoded, String> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let decoder =
            image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let (w, h) = decoder.dimensions();
        // RGSS keeps a boolean, not a finite loop counter. Finite animated
        // GIFs were also treated as looping by the old decoder.
        let frames = decoder
            .into_frames()
            .collect_frames()
            .map_err(|e| e.to_string())?;
        let delay = frames.first().map(|f| f.delay().numer_denom_ms());
        let fps = delay.map_or(fallback_fps, |(n, d)| {
            if n == 0 {
                f32::INFINITY
            } else {
                1000.0 * d as f32 / n as f32
            }
        });
        if frames.is_empty() {
            return Err("GIF contains no frames".into());
        }
        Ok(Decoded {
            size: [w as i32, h as i32],
            frames: frames
                .into_iter()
                .map(|f| f.into_buffer().into_raw())
                .collect(),
            fps,
            looping: true,
        })
    } else {
        let image = crate::images::decode_rgba(bytes).ok_or("Failed to decode bitmap")?;
        Ok(Decoded {
            size: [image.width() as i32, image.height() as i32],
            frames: vec![image.into_raw()],
            fps: fallback_fps,
            looping: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Delay, Frame, Rgba, RgbaImage};
    #[test]
    fn gif_frames_are_composited_with_delays() {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for rgba in [[255, 0, 0, 255], [0, 255, 0, 255]] {
                encoder
                    .encode_frame(Frame::from_parts(
                        RgbaImage::from_pixel(2, 2, Rgba(rgba)),
                        0,
                        0,
                        Delay::from_numer_denom_ms(100, 1),
                    ))
                    .unwrap();
            }
        }
        let d = decode(&bytes, 40.0).unwrap();
        assert_eq!(d.size, [2, 2]);
        assert_eq!(d.frames.len(), 2);
        assert_eq!(&d.frames[1][..4], &[0, 255, 0, 255]);
        assert_eq!(d.fps, 10.0);
    }
    #[test]
    fn damaged_images_are_errors() {
        assert!(decode(b"GIF89a", 40.0).is_err());
        assert!(decode(b"junk", 40.0).is_err());
    }
}
