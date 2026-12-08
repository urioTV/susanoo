//! The text packet `bitmap_marshal` builds, against the bytes the deleted
//! `runtime/mkxp-z/src/display/bitmap-marshal.inc` produced for the same
//! inputs.
//!
//! The fixtures were captured from a throwaway C++ program that compiled the
//! inc's `textStyle`, `fontFaces`, `colorBytes` and `FLAG_*` enum verbatim
//! against stub `Bitmap`/`Font`/`Color` values (the inc needs the whole engine
//! to link, so only those classes and the `run()` info lookup were stubbed).
//! The stub face handles are `0x1000`/`0x1080` for the bitmap's font and
//! `0x2000`/`0x2080` for its hires counterpart's, which is what the stub font
//! source here hands out, so every byte of the 88 compares.
//!
//! The pointer fields are compared as their 64-bit little-endian bytes, as
//! the packet holds them; the rest is plain `i32`/`f32`/`u8`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::RefCell;
use std::mem::size_of;

use super::*;

/// A: a bitmap with real content, every style flag, both colours.
const PACKET_A: [u8; 88] = [
    0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x20, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xfb, 0xff, 0xff, 0xff, 0x0a, 0x00, 0x00, 0x00,
    0x2c, 0x01, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x7f, 0x00, 0x00, 0x00,
    0xff, 0x80, 0x40, 0xff, 0x00, 0x00, 0x00, 0x80,
];

/// B: a hires bitmap: the hires font's faces, its sizes and multiplier.
const PACKET_B: [u8; 88] = [
    0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x80, 0x02, 0x00, 0x00, 0xe0, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00,
    0xc0, 0x03, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe9, 0x00, 0x00, 0x00,
    0x0a, 0x14, 0x1e, 0x28, 0x32, 0x3c, 0x46, 0x50,
];

/// C: a zero-sized bitmap measured (`textSize` never takes hires).
const PACKET_C: [u8; 88] = [
    0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// D: colours far outside 0..255, and a bitmap 2.5 times its lores.
const PACKET_D: [u8; 88] = [
    0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x64, 0x00, 0x00, 0x00, 0x32, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x0c, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x43, 0x00, 0x00, 0x00,
    0x00, 0xff, 0x0c, 0xff, 0xff, 0x00, 0x80, 0x00,
];

/// E: the engine's default font: its multiplier is never set.
const PACKET_E: [u8; 88] = [
    0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xc8, 0x00, 0x00, 0x00, 0x64, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x02, 0x03, 0x04, 0x00, 0x00, 0x00, 0x00,
];

/// One `Font` object the stub registry has.
struct Object {
    id: i32,
    style: i32,
    plain: usize,
    outline: usize,
}

/// What one call into the font source was, in order.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Call {
    Mult(i32, f32),
    Style(i32),
    Face(i32, i32),
}

/// The font source the fixtures were captured with: fixed styles and face
/// handles, and a record of the calls for the order of the packet.
#[derive(Default)]
struct Stubs {
    objects: Vec<Object>,
    calls: RefCell<Vec<Call>>,
}

impl Stubs {
    fn new(objects: Vec<Object>) -> Self {
        Self {
            objects,
            calls: RefCell::new(Vec::new()),
        }
    }

    fn object(&self, id: i32) -> Result<&Object, String> {
        self.objects
            .iter()
            .find(|object| object.id == id)
            .ok_or_else(|| format!("no Font object {id}"))
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

impl FontSource for Stubs {
    fn style(&self, object: i32) -> Result<i32, String> {
        self.calls.borrow_mut().push(Call::Style(object));
        Ok(self.object(object)?.style)
    }

    fn set_hires_mult(&self, object: i32, mult: f32) -> Result<(), String> {
        self.calls.borrow_mut().push(Call::Mult(object, mult));
        self.object(object)?;
        Ok(())
    }

    fn face(&self, object: i32, outline: i32) -> Result<usize, String> {
        self.calls.borrow_mut().push(Call::Face(object, outline));
        let object = self.object(object)?;
        Ok(if outline == 0 {
            object.plain
        } else {
            object.outline
        })
    }
}

/// A request with everything at zero.
fn request() -> TextRequest {
    TextRequest {
        font: 1,
        hires_font: 0,
        flags: 0,
        height_reporting: 0,
        rect: [0; 4],
        align: 0,
        color: [0.0; 4],
        outline_color: [0.0; 4],
        size: [0, 0],
        lores_width: 0,
        mult: 1.0,
        hires: None,
    }
}

/// The packet, as the engine's ABI sees it.
fn bytes(style: &TextStyle) -> Vec<u8> {
    assert_eq!(size_of::<TextStyle>(), 88);
    // SAFETY: TextStyle is repr(C) and has no padding beyond the fields the
    // C struct had (the layout test above and in bitmap_text hold it).
    let raw = unsafe {
        std::slice::from_raw_parts(
            (style as *const TextStyle).cast::<u8>(),
            size_of::<TextStyle>(),
        )
    };
    raw.to_vec()
}

/// Asserts the whole packet, byte for byte.
fn assert_packet(got: &TextStyle, want: &[u8; 88], case: &str) {
    let got = bytes(got);
    for (at, (left, right)) in got.iter().zip(want.iter()).enumerate() {
        assert_eq!(
            left, right,
            "{case}: byte {at} differs (got {got:02x?}, want {want:02x?})"
        );
    }
    assert_eq!(got.len(), want.len(), "{case}: packet size");
}

/// A bitmap with a real font, colours and rectangle in every field.
fn plain_bitmap() -> (Stubs, TextRequest) {
    let mut request = request();
    request.color = [255.0, 128.0, 64.0, 255.0];
    request.outline_color = [0.0, 0.0, 0.0, 128.0];
    request.size = [32, 32];
    request.rect = [-5, 10, 300, 40];
    request.align = 1;
    request.flags = OUTLINE_CROP | KERNING;
    (
        Stubs::new(vec![Object {
            id: 1,
            style: STYLE_BOLD | STYLE_ITALIC | STYLE_SHADOW | STYLE_OUTLINE | STYLE_SOLID,
            plain: 0x1000,
            outline: 0x1080,
        }]),
        request,
    )
}

#[test]
fn packets_match_the_deleted_c_glue() {
    /* A: every style flag, an outline face, both colours. */
    {
        let (stubs, request) = plain_bitmap();
        let style = text_style(&request, &stubs).unwrap();
        assert_packet(&style, &PACKET_A, "A");
    }

    /* B: the hires font's own faces, sizes and multiplier. */
    {
        let mut request = request();
        request.hires_font = 2;
        request.height_reporting = 1;
        request.color = [10.0, 20.0, 30.0, 40.0];
        request.outline_color = [50.0, 60.0, 70.0, 80.0];
        request.size = [640, 480];
        request.flags = OUTLINE_CROP | KERNING;
        request.hires = Some(Hires {
            size: [1280, 960],
            mult: 2.0,
        });
        let stubs = Stubs::new(vec![
            Object {
                id: 1,
                style: STYLE_BOLD | STYLE_OUTLINE,
                plain: 0x1000,
                outline: 0x1080,
            },
            Object {
                id: 2,
                style: STYLE_BOLD | STYLE_OUTLINE,
                plain: 0x2000,
                outline: 0x2080,
            },
        ]);
        let style = text_style(&request, &stubs).unwrap();
        assert_packet(&style, &PACKET_B, "B");
    }

    /* C: a zero-sized bitmap, measured. */
    {
        let request = request();
        let stubs = Stubs::new(vec![Object {
            id: 1,
            style: 0,
            plain: 0x1000,
            outline: 0x1080,
        }]);
        let style = text_style(&request, &stubs).unwrap();
        assert_packet(&style, &PACKET_C, "C");
        assert_eq!((style.bitmap_width, style.bitmap_height), (0, 0));
        assert_eq!(style.flags, 0);
    }

    /* D: channels outside 0..255, clamped and truncated. */
    {
        let mut request = request();
        request.color = [-10.0, 300.0, 12.7, 255.9];
        request.outline_color = [255.5, -0.4, 128.0, 0.0];
        request.size = [100, 50];
        request.lores_width = 40;
        request.mult = 2.5;
        request.rect = [7, 9, 0, 12];
        request.align = 2;
        request.flags = KERNING;
        let stubs = Stubs::new(vec![Object {
            id: 1,
            style: STYLE_BOLD | STYLE_ITALIC,
            plain: 0x1000,
            outline: 0x1080,
        }]);
        let style = text_style(&request, &stubs).unwrap();
        assert_packet(&style, &PACKET_D, "D");
    }

    /* E: the engine's default font keeps its multiplier. */
    {
        let mut request = request();
        request.flags = DEFAULT_FONT;
        request.color = [1.0, 2.0, 3.0, 4.0];
        request.size = [200, 100];
        let stubs = Stubs::new(vec![Object {
            id: 1,
            style: STYLE_BOLD,
            plain: 0x1000,
            outline: 0x1080,
        }]);
        let style = text_style(&request, &stubs).unwrap();
        assert_packet(&style, &PACKET_E, "E");
        assert_eq!(
            stubs.calls(),
            vec![Call::Style(1), Call::Face(1, 0)],
            "the default font's multiplier must not be set"
        );
    }
}

#[test]
fn the_multiplier_is_set_before_the_faces_resolve() {
    let mut request = request();
    request.hires_font = 2;
    request.mult = 2.0;
    request.hires = Some(Hires {
        size: [4, 4],
        mult: 2.0,
    });
    let stubs = Stubs::new(vec![
        Object {
            id: 1,
            style: STYLE_OUTLINE,
            plain: 0x1000,
            outline: 0x1080,
        },
        Object {
            id: 2,
            style: STYLE_OUTLINE,
            plain: 0x2000,
            outline: 0x2080,
        },
    ]);
    let style = text_style(&request, &stubs).unwrap();
    assert_eq!(
        stubs.calls(),
        vec![
            Call::Mult(1, 2.0),
            Call::Style(1),
            Call::Face(1, 0),
            Call::Face(1, OUTLINE_SIZE),
            Call::Mult(2, 2.0),
            Call::Style(2),
            Call::Face(2, 0),
            Call::Face(2, OUTLINE_SIZE),
        ]
    );
    assert_eq!(style.flags & FLAG_HIRES, FLAG_HIRES);
    assert_eq!(style.flags & FLAG_OUTLINE, FLAG_OUTLINE);
}

#[test]
fn a_measured_text_never_carries_a_hires_counterpart() {
    let mut request = request();
    request.hires_font = 2;
    let stubs = Stubs::new(vec![
        Object {
            id: 1,
            style: STYLE_BOLD,
            plain: 0x1000,
            outline: 0x1080,
        },
        Object {
            id: 2,
            style: STYLE_BOLD,
            plain: 0x2000,
            outline: 0x2080,
        },
    ]);
    let style = text_style(&request, &stubs).unwrap();
    assert_eq!(style.flags & FLAG_HIRES, 0);
    assert!(style.hires_font0.is_null());
    assert!(style.hires_font_outline.is_null());
    assert_eq!((style.hires_width, style.hires_height), (0, 0));
    assert!(!stubs.calls().contains(&Call::Style(2)));
}

#[test]
fn a_font_object_the_host_lacks_is_refused() {
    let request = request();
    let stubs = Stubs::new(Vec::new());
    assert!(text_style(&request, &stubs).is_err());
}

#[test]
fn colour_channels_clamp_and_truncate_as_the_engine_did() {
    assert_eq!(color_bytes([0.0, 255.0, 128.0, 1.0]), [0, 255, 128, 1]);
    assert_eq!(color_bytes([-0.4, 255.9, 12.7, 200.2]), [0, 255, 12, 200]);
    assert_eq!(
        color_bytes([f64::INFINITY, f64::NEG_INFINITY, 0.0, 0.5]),
        [255, 0, 0, 0]
    );
    /* A NaN fell through the clamp and the C cast made it 0. */
    assert_eq!(color_bytes([f64::NAN, 1.0, 2.0, 3.0]), [0, 1, 2, 3]);
}

/// The fields of the packet, as the old host ABI documents them for
/// `MKXPZ_BITMAP_TEXT` / `MKXPZ_BITMAP_TEXT_SIZE`.
#[test]
fn the_packet_fields_are_the_ones_the_header_documents() {
    let packet = crate::bitmap_host::Request {
        op: crate::bitmap_host::op::TEXT,
        source: 7,
        rect: [1, 2, 3, 4],
        other: [9, 2, DEFAULT_FONT | KERNING, 1],
        values: [10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0],
        now: 0.0,
        data: std::ptr::null(),
        length: 0,
        text: std::ptr::null(),
        result: std::ptr::null_mut(),
    };
    let hires = Hires {
        size: [20, 30],
        mult: 2.0,
    };
    let request = TextRequest::from_packet(&packet, [640, 480], 320, 2.0, Some(hires));
    assert_eq!(request.font, 7);
    assert_eq!(request.hires_font, 9, "other[0] is the hires Font object");
    assert_eq!(request.align, 2, "other[1] is the alignment");
    assert_eq!(
        request.flags,
        DEFAULT_FONT | KERNING,
        "other[2] is the MKXPZ_TEXT_* word"
    );
    assert_eq!(
        request.height_reporting, 1,
        "other[3] is fontHeightReporting"
    );
    assert_eq!(request.rect, [1, 2, 3, 4], "rect is the target rectangle");
    assert_eq!(
        request.color,
        [10.0, 11.0, 12.0, 13.0],
        "values[0..4] is the colour"
    );
    assert_eq!(
        request.outline_color,
        [14.0, 15.0, 16.0, 17.0],
        "values[4..8] is the outline colour"
    );
    assert_eq!(request.size, [640, 480]);
    assert_eq!(request.lores_width, 320);
    assert_eq!(request.mult, 2.0);
    assert_eq!(request.hires, Some(hires));
}

#[test]
fn no_flags_means_no_bits() {
    let mut request = request();
    request.font = 0;
    request.hires_font = 0;
    let stubs = Stubs::new(vec![Object {
        id: 0,
        style: 0,
        plain: 0,
        outline: 0,
    }]);
    let style = text_style(&request, &stubs).unwrap();
    assert_eq!(style.flags, 0);
    assert_eq!(style.rgba, [0; 4]);
    assert_eq!(style.outline_rgba, [0; 4]);
    assert!(style.font0.is_null());
    assert!(style.font_outline.is_null());
}
