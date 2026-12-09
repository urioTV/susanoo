//! The tilemap atlas operations as bytes, for the WASI guest to hand to the
//! native renderer (`render_guest.rs` encodes, the host decodes). Little-endian
//! `i32` words; `CopyPixels` and `Upload` carry their rows inline, so nothing
//! points into guest memory once the call returns.

use susanoo_scene::tilemap::{AtlasOp, Pixels};

/// The first id of a kept frame (`Graphics.freeze`), apart from the bitmaps'.
pub const FIRST_KEEP: i32 = 1 << 26;

const CREATE: i32 = 0;
const COPY: i32 = 1;
const COPY_PIXELS: i32 = 2;
const UPLOAD: i32 = 3;

fn word(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Encodes `ops`. A `CopyPixels` row source is read here, through its
/// pointer, which is the guest's own memory.
pub fn encode(ops: &[AtlasOp]) -> Vec<u8> {
    let mut out = Vec::new();
    for op in ops {
        match op {
            AtlasOp::Create { id, width, height } => {
                for value in [CREATE, *id, *width, *height] {
                    word(&mut out, value);
                }
            }
            AtlasOp::Copy {
                dst,
                pos,
                src,
                rect,
            } => {
                for value in [
                    COPY, *dst, pos[0], pos[1], *src, rect[0], rect[1], rect[2], rect[3],
                ] {
                    word(&mut out, value);
                }
            }
            AtlasOp::CopyPixels {
                dst,
                pos,
                pixels,
                rect,
            } => {
                // Only the rectangle is sent, as tightly packed rows.
                let rows = cropped(*pixels, *rect);
                for value in [COPY_PIXELS, *dst, pos[0], pos[1], rect[2], rect[3]] {
                    word(&mut out, value);
                }
                word(&mut out, rows.len() as i32);
                out.extend_from_slice(&rows);
            }
            AtlasOp::Upload {
                id,
                pos,
                width,
                height,
                pixels,
            } => {
                for value in [UPLOAD, *id, pos[0], pos[1], *width, *height] {
                    word(&mut out, value);
                }
                word(&mut out, pixels.len() as i32);
                out.extend_from_slice(pixels);
            }
        }
    }
    out
}

/// `rect` of `pixels` as packed RGBA rows; empty when it falls outside.
fn cropped(pixels: Pixels, rect: [i32; 4]) -> Vec<u8> {
    let [x, y, w, h] = rect;
    if pixels.data.is_null()
        || x < 0
        || y < 0
        || w <= 0
        || h <= 0
        || x + w > pixels.width
        || y + h > pixels.height
    {
        return Vec::new();
    }
    let mut rows = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = (row * pixels.pitch + x * 4) as usize;
        // SAFETY: the rows are the engine's live mega surface, `pitch` bytes
        // apart, and the rectangle was checked against its size above.
        let line = unsafe { std::slice::from_raw_parts(pixels.data.add(start), (w * 4) as usize) };
        rows.extend_from_slice(line);
    }
    rows
}

/// Length and row stride for a nonempty RGBA rectangle.
fn rgba_layout(w: i32, h: i32) -> Option<(usize, i32)> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let pitch = w.checked_mul(4)?;
    Some(((pitch as usize).checked_mul(h as usize)?, pitch))
}

/// Decodes what [`encode`] wrote. `keep` holds the inline rows the returned
/// `CopyPixels` operations point at; it must outlive them. `None` for bytes
/// that are not a whole encoding.
pub fn decode(bytes: &[u8], keep: &mut Vec<Vec<u8>>) -> Option<Vec<AtlasOp>> {
    let mut at = 0usize;
    let next = |at: &mut usize| -> Option<i32> {
        let value = i32::from_le_bytes(bytes.get(*at..*at + 4)?.try_into().ok()?);
        *at += 4;
        Some(value)
    };
    let mut ops = Vec::new();
    while at < bytes.len() {
        match next(&mut at)? {
            CREATE => ops.push(AtlasOp::Create {
                id: next(&mut at)?,
                width: next(&mut at)?,
                height: next(&mut at)?,
            }),
            COPY => {
                let dst = next(&mut at)?;
                let pos = [next(&mut at)?, next(&mut at)?];
                let src = next(&mut at)?;
                let rect = [
                    next(&mut at)?,
                    next(&mut at)?,
                    next(&mut at)?,
                    next(&mut at)?,
                ];
                ops.push(AtlasOp::Copy {
                    dst,
                    pos,
                    src,
                    rect,
                });
            }
            COPY_PIXELS => {
                let dst = next(&mut at)?;
                let pos = [next(&mut at)?, next(&mut at)?];
                let (w, h) = (next(&mut at)?, next(&mut at)?);
                let len = usize::try_from(next(&mut at)?).ok()?;
                let (expected, pitch) = rgba_layout(w, h)?;
                if len != expected {
                    return None;
                }
                let end = at.checked_add(len)?;
                keep.push(bytes.get(at..end)?.to_vec());
                at = end;
                let data = keep.last()?.as_ptr();
                ops.push(AtlasOp::CopyPixels {
                    dst,
                    pos,
                    pixels: Pixels {
                        data,
                        width: w,
                        height: h,
                        pitch,
                    },
                    rect: [0, 0, w, h],
                });
            }
            UPLOAD => {
                let id = next(&mut at)?;
                let pos = [next(&mut at)?, next(&mut at)?];
                let (width, height) = (next(&mut at)?, next(&mut at)?);
                let len = usize::try_from(next(&mut at)?).ok()?;
                if len != rgba_layout(width, height)?.0 {
                    return None;
                }
                let end = at.checked_add(len)?;
                let pixels = bytes.get(at..end)?.to_vec();
                at = end;
                ops.push(AtlasOp::Upload {
                    id,
                    pos,
                    width,
                    height,
                    pixels,
                });
            }
            _ => return None,
        }
    }
    Some(ops)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_round_trips() {
        let rows: Vec<u8> = (0..4 * 4 * 3).map(|v| v as u8).collect();
        let ops = vec![
            AtlasOp::Create {
                id: 7,
                width: 64,
                height: 32,
            },
            AtlasOp::Copy {
                dst: 7,
                pos: [1, 2],
                src: 9,
                rect: [3, 4, 5, 6],
            },
            AtlasOp::CopyPixels {
                dst: 7,
                pos: [8, 9],
                pixels: Pixels {
                    data: rows.as_ptr(),
                    width: 4,
                    height: 3,
                    pitch: 16,
                },
                rect: [1, 1, 2, 2],
            },
            AtlasOp::Upload {
                id: 7,
                pos: [0, 0],
                width: 1,
                height: 1,
                pixels: vec![1, 2, 3, 4],
            },
        ];
        let mut keep = Vec::new();
        let decoded = decode(&encode(&ops), &mut keep).expect("decodes");
        assert_eq!(decoded[..2], ops[..2]);
        assert_eq!(decoded[3], ops[3]);
        let AtlasOp::CopyPixels { pixels, rect, .. } = decoded[2] else {
            panic!("copy pixels")
        };
        assert_eq!(rect, [0, 0, 2, 2]);
        // SAFETY: the decoded rows live in `keep`.
        let got = unsafe { std::slice::from_raw_parts(pixels.data, 16) };
        assert_eq!(got, [&rows[20..28], &rows[36..44]].concat());
    }

    #[test]
    fn a_truncated_encoding_is_refused() {
        let bytes = encode(&[AtlasOp::Create {
            id: 1,
            width: 2,
            height: 3,
        }]);
        assert!(decode(&bytes[..bytes.len() - 1], &mut Vec::new()).is_none());
    }
}
