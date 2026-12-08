//! The host's packet layouts and opcode lists.
//!
//! These were the C ABI's, checked against `runtime/mkxp-z/src/susanoo-host.h`.
//! The C++ engine is gone and the header with it, so the lists below are the
//! frozen reference: the packets still cross `susanoo-ruby`'s Rust function
//! pointers, and a field inserted at a different offset or an opcode moved in
//! the list is a silent call-the-wrong-function bug.

const RUST: &str = include_str!("../src/render.rs");

#[test]
fn bitmap_packets_keep_their_layout() {
    use std::mem::{offset_of, size_of};
    use susanoo::bitmap_host::{HostBitmap, Reply, Request};
    assert_eq!(size_of::<Request>(), 144);
    assert_eq!(offset_of!(Request, values), 40);
    assert_eq!(offset_of!(Request, data), 112);
    assert_eq!(offset_of!(Request, result), 136);
    assert_eq!(size_of::<Reply>(), 136);
    assert_eq!(offset_of!(Reply, text), 128);
    assert_eq!(size_of::<HostBitmap>(), 16);
    assert_eq!(size_of::<susanoo::bitmap_text::TextStyle>(), 88);
    assert_eq!(size_of::<susanoo_scene::bitmap_child::Frame>(), 140);
    assert_eq!(size_of::<susanoo_scene::bitmap_child::Output>(), 36);
}

/// The fields of `MkxpzHostRender`, in the header's order.
const RENDER_FIELDS: &[&str] = &[
    "beginframe",
    "endframe",
    "uploadtexture",
    "freetexture",
    "drawquad",
    "snapshot",
    "begintarget",
    "endtarget",
    "keepframe",
    "transition",
    "bitmapfill",
    "bitmapcopy",
    "bitmapblend",
    "bitmapgradient",
    "bitmaphue",
    "bitmapblur",
    "screenonhost",
    "readtexture",
    "maxtexturesize",
    "bitmapradialblur",
    "bitmapcreate",
    "bitmapfree",
    "bitmapsize",
    "bitmaptexture",
    "bitmappixels",
    "bitmapread",
    "bitmapwrite",
    "pushclip",
    "popclip",
    "user",
];

fn normalise(name: &str) -> String {
    name.replace('_', "").to_ascii_lowercase()
}

#[test]
fn render_host_field_order_matches_the_frozen_abi() {
    let rust = RUST
        .split_once("pub struct HostRender {")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    let rust_fields: Vec<_> = rust
        .lines()
        .filter_map(|line| line.trim().split_once(':'))
        .map(|(name, _)| match name {
            "read_texture_fn" => "readtexture".into(),
            name => normalise(name),
        })
        .collect();
    assert_eq!(RENDER_FIELDS, rust_fields, "MkxpzHostRender field order");
}

#[test]
fn graphics_packets_keep_their_layout() {
    use std::mem::{offset_of, size_of};
    use susanoo::graphics_host::{HostGraphics, Reply, Request};
    assert_eq!(size_of::<Request>(), 88);
    assert_eq!(offset_of!(Request, values), 24);
    assert_eq!(size_of::<Reply>(), 264);
    assert_eq!(offset_of!(Reply, flags), 256);
    assert_eq!(size_of::<HostGraphics>(), 16);
}

/// `MkxpzGraphicsOp`, in the header's order.
const GRAPHICS_OPCODES: &[&str] = &[
    "CREATE",
    "STATE",
    "SET_FRAME_RATE",
    "SET_BRIGHTNESS",
    "SET_FRAMESKIP",
    "SET_FIXED_ASPECT",
    "SET_SMOOTH_SCALING",
    "SET_INTEGER_SCALING",
    "SET_LAST_MILE",
    "SET_THREADSAFE",
    "SET_SCALE",
    "RESET",
    "FRAME_RESET",
    "AVERAGE_FPS",
    "AVG_SAMPLE",
    "APPLY_SPEED",
    "DELAY",
    "FRAME_DONE",
    "FRAME_SKIP_REQUIRED",
    "RESET_ADJUST",
    "WINDOW_RESIZED",
    "SET_LAYOUT",
    "RESIZE_SCREEN",
    "FREEZE",
    "TRANSITION_BEGIN",
    "TRANSITION_STEP",
    "TRANSITION_END",
    "FADE_STEP",
    "SET_LAST_UPDATE",
    "GET_DELTA",
    "RESIZE_WINDOW_CHECK",
    "SCALE",
    "SET_FRAME_COUNT",
    "FADE_BEGIN",
    "REPEAT_FPS",
    "DISPLAY_SIZE",
    "UPDATE_STEP",
    "SCREEN_DIM",
];

#[test]
fn graphics_opcode_names_and_order_match_the_frozen_abi() {
    let source = include_str!("../src/graphics_host.rs");
    let body = source
        .split_once("pub mod op {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let fields: Vec<_> = body
        .lines()
        .filter_map(|l| l.trim().strip_prefix("pub const "))
        .collect();
    assert_eq!(GRAPHICS_OPCODES.len(), fields.len());
    for (i, (expected, r)) in GRAPHICS_OPCODES.iter().zip(fields).enumerate() {
        let (name, value) = r.split_once(": i32 = ").unwrap();
        assert_eq!(*expected, name);
        assert_eq!(value.trim_end_matches(';').parse::<usize>().unwrap(), i);
    }
}

#[test]
fn font_packets_keep_their_layout() {
    use std::mem::{offset_of, size_of};
    use susanoo::font_host::{HostFonts, Reply, Request};
    assert_eq!(size_of::<Request>(), 80);
    assert_eq!(offset_of!(Request, values), 24);
    assert_eq!(offset_of!(Request, data), 56);
    assert_eq!(offset_of!(Request, length), 64);
    assert_eq!(offset_of!(Request, name), 72);
    assert_eq!(size_of::<Reply>(), 808);
    assert_eq!(offset_of!(Reply, values), 24);
    assert_eq!(offset_of!(Reply, text), 40);
    assert_eq!(offset_of!(Reply, list), 296);
    assert_eq!(size_of::<HostFonts>(), 24);
}

/// `MkxpzFontOp`, in the header's order.
const FONT_OPCODES: &[&str] = &[
    "CREATE",
    "ADD_SUBSTITUTION",
    "ADD_FILE",
    "SET_DEFAULT_FAMILY",
    "PRESENT",
    "LOAD",
    "BUNDLED",
    "OBJECT_CREATE",
    "OBJECT_CLONE",
    "OBJECT_FREE",
    "OBJECT_SET_NAMES",
    "OBJECT_SET_SIZE",
    "OBJECT_SET_HIRES",
    "OBJECT_STATE",
    "OBJECT_SET_FLAG",
    "OBJECT_RESOLVE",
    "DEFAULTS_INIT",
    "DEFAULTS_GET",
    "DEFAULTS_SET",
    "DEFAULTS_SET_NAMES",
    "DOES_EXIST",
    "OBJECT_COPY",
    "OBJECT_COLOR",
    "OBJECT_SET_DEFAULT",
];

#[test]
fn font_opcode_names_and_order_match_the_frozen_abi() {
    let source = include_str!("../src/font_host.rs");
    let body = source
        .split_once("pub mod op {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let fields: Vec<_> = body
        .lines()
        .filter_map(|l| l.trim().strip_prefix("pub const "))
        .collect();
    assert_eq!(FONT_OPCODES.len(), fields.len());
    for (i, (expected, r)) in FONT_OPCODES.iter().zip(fields).enumerate() {
        let (name, value) = r.split_once(": i32 = ").unwrap();
        assert_eq!(*expected, name);
        assert_eq!(value.trim_end_matches(';').parse::<usize>().unwrap(), i);
    }
}
