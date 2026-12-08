//! Image decoding and encoding for the Rust side, through the `image` crate.
//!
//! [`decode_rgba`] reads the pictures that bitmaps load (`bitmap_decode.rs`),
//! and [`encode_rgba`] writes what `Bitmap#to_file` saves (`bitmap_host.rs`).
//! Both are plain Rust functions: the engine reaches them through its bitmap
//! host ABI, not through a table of its own.

use std::ffi::c_int;
use std::io::BufWriter;
use std::path::Path;

use image::{ExtendedColorType, ImageEncoder, ImageReader, RgbaImage};

/// PNG, as `bitmap_host` numbers the `Bitmap#to_file` formats.
pub const FORMAT_PNG: c_int = 1;
/// JPEG, as `bitmap_host` numbers the `Bitmap#to_file` formats.
pub const FORMAT_JPEG: c_int = 2;

/// JPEG quality for `Bitmap#to_file`, the value mkxp-z has always used.
const JPEG_QUALITY: u8 = 90;

/// Decodes an image file into RGBA8 (straight alpha). The format is taken
/// from the bytes, not the name: RPG Maker games often carry a PNG named
/// `.jpg` or the reverse.
pub fn decode_rgba(bytes: &[u8]) -> Option<RgbaImage> {
    let reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.format()?;
    Some(reader.decode().ok()?.to_rgba8())
}

/// Writes RGBA pixels as PNG or JPEG. JPEG has no alpha; it is dropped.
pub fn encode_rgba(
    path: &Path,
    format: c_int,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|err| err.to_string())?;
    let writer = BufWriter::new(file);
    match format {
        FORMAT_PNG => image::codecs::png::PngEncoder::new(writer)
            .write_image(rgba, width, height, ExtendedColorType::Rgba8)
            .map_err(|err| err.to_string()),
        FORMAT_JPEG => {
            let rgb: Vec<u8> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
                .collect();
            image::codecs::jpeg::JpegEncoder::new_with_quality(writer, JPEG_QUALITY)
                .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
                .map_err(|err| err.to_string())
        }
        other => Err(format!("unknown image format {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> RgbaImage {
        RgbaImage::from_fn(3, 2, |x, y| {
            image::Rgba([x as u8 * 80, y as u8 * 120, 7, if x == 0 { 0 } else { 255 }])
        })
    }

    fn png_bytes(image: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        out
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("susanoo-images-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn a_png_decodes_to_exact_rgba_with_its_alpha() {
        let image = sample();
        let decoded = decode_rgba(&png_bytes(&image)).expect("decodes");
        assert_eq!(decoded, image, "pixels and alpha survive");
    }

    #[test]
    fn the_format_comes_from_the_bytes_not_the_name() {
        // Saved as JPEG, decoded without a name: the content decides.
        let path = temp("misnamed.png");
        encode_rgba(&path, FORMAT_JPEG, sample().as_raw(), 3, 2).unwrap();
        let decoded = decode_rgba(&std::fs::read(&path).unwrap()).expect("a JPEG decodes");
        assert_eq!((decoded.width(), decoded.height()), (3, 2));
        assert!(
            decoded.pixels().all(|pixel| pixel[3] == 255),
            "JPEG is opaque"
        );
    }

    #[test]
    fn rubbish_is_refused_not_a_panic() {
        assert!(decode_rgba(b"").is_none());
        assert!(decode_rgba(b"not an image at all").is_none());
        let mut truncated = png_bytes(&sample());
        truncated.truncate(truncated.len() / 2);
        assert!(decode_rgba(&truncated).is_none());
    }

    #[test]
    fn bmp_and_webp_decode_too() {
        for format in [image::ImageFormat::Bmp, image::ImageFormat::WebP] {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(sample())
                .write_to(&mut out, format)
                .unwrap();
            let decoded = decode_rgba(out.get_ref()).unwrap_or_else(|| panic!("{format:?}"));
            assert_eq!((decoded.width(), decoded.height()), (3, 2));
        }
    }
}
