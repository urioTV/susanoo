//! The font registry and the `Font` objects, kept by the host.
//!
//! `MkxpzHostFonts` (see the old host ABI) replaces the lookup machinery of
//! the deleted `runtime/mkxp-z/src/display/font.cpp`: which file a family
//! resolves to, the substitutions, the size-to-ppem decision, the pool of faces,
//! the name picks and the statics `Font` keeps.
//!
//! **The objects are the host's too.** A `Font` is an id, its attributes, the
//! faces it resolved and its four `Color`s: the two it owns (clones of the
//! class defaults, freed with it) and the two Ruby reads as `#color` and
//! `#out_color` (clones the Ruby `Color` objects own, made here and wrapped in
//! `crates/susanoo-ruby/src/font.rs`). Nothing in C++ holds a `Font` any more:
//! `Bitmap` is the host's too, and `display/font.h` is one table call
//! (`MKXPZ_FONT_SET_DEFAULT_FAMILY`).
//!
//! Two kinds of answers come back through one request/reply packet: a face
//! (the same `susanoo_font::Font` handles `fonts.rs` opens, drawn through
//! `MkxpzHostFont`) and small values. Every entry point is caught: a panic
//! gives the engine a failure, never an unwind across the C boundary.
//!
//! Deliberate deviations from the C++, all invisible: a font file's bytes are
//! read once when the "Fonts/" scan finds it (upstream re-read it for every new
//! size), a face is opened directly at its ppem instead of being created
//! empty and sized afterwards, and the bundled fallback font is compiled into
//! this crate instead of being embedded by the engine's meson assets.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::ptr;
use std::sync::{LazyLock, Mutex};

use susanoo_font::Style;
use susanoo_font::registry::{self, FontSet};
use susanoo_ruby::engine::Kind;
use susanoo_ruby::font::{Flag, FontFailure};
use susanoo_ruby::values::Handle;

use crate::etc_host::Color;
use crate::fonts::open_handle;

/// The engine's bundled fallback font, compiled into the host because the
/// registry is the host's now. The default is Liberation Sans
/// (`runtime/fonts/liberation.ttf`). The `cjk-fallback-font` feature of
/// this crate chooses WenQuanYi Micro Hei (`wqymicrohei.ttf`) instead, as the
/// meson option `cjk_fallback_font` did before the port. Only the chosen file is
/// compiled in: the CJK one is 4.5 MB.
#[cfg(not(feature = "cjk-fallback-font"))]
pub(crate) const BUNDLED_FONT: &[u8] = include_bytes!("../../../runtime/fonts/liberation.ttf");

#[cfg(feature = "cjk-fallback-font")]
pub(crate) const BUNDLED_FONT: &[u8] = include_bytes!("../../../runtime/fonts/wqymicrohei.ttf");

/// `MkxpzFontOp` from the old host ABI, in order.
pub mod op {
    pub const CREATE: i32 = 0;
    pub const ADD_SUBSTITUTION: i32 = 1;
    pub const ADD_FILE: i32 = 2;
    pub const SET_DEFAULT_FAMILY: i32 = 3;
    pub const PRESENT: i32 = 4;
    pub const LOAD: i32 = 5;
    pub const BUNDLED: i32 = 6;
    pub const OBJECT_CREATE: i32 = 7;
    pub const OBJECT_CLONE: i32 = 8;
    pub const OBJECT_FREE: i32 = 9;
    pub const OBJECT_SET_NAMES: i32 = 10;
    pub const OBJECT_SET_SIZE: i32 = 11;
    pub const OBJECT_SET_HIRES: i32 = 12;
    pub const OBJECT_STATE: i32 = 13;
    pub const OBJECT_SET_FLAG: i32 = 14;
    pub const OBJECT_RESOLVE: i32 = 15;
    pub const DEFAULTS_INIT: i32 = 16;
    pub const DEFAULTS_GET: i32 = 17;
    pub const DEFAULTS_SET: i32 = 18;
    pub const DEFAULTS_SET_NAMES: i32 = 19;
    pub const DOES_EXIST: i32 = 20;
    pub const OBJECT_COPY: i32 = 21;
    pub const OBJECT_COLOR: i32 = 22;
    /// The engine's own default `Font` object (`SharedState::defaultFont`).
    pub const OBJECT_SET_DEFAULT: i32 = 23;
}

/// `MKXPZ_FONT_FLAG_*`.
pub const FLAG_CHANGED: i32 = 1;
pub const FLAG_FOUND: i32 = 2;
pub const FLAG_ILLEGAL: i32 = 4;

/// `MKXPZ_FONT_STYLE_*`.
pub const STYLE_BOLD: i32 = 1;
pub const STYLE_ITALIC: i32 = 2;
pub const STYLE_OUTLINE: i32 = 4;
pub const STYLE_SHADOW: i32 = 8;
pub const STYLE_SOLID: i32 = 16;

/// `MKXPZ_FONT_DEFAULT_*`.
pub const DEFAULT_SIZE: i32 = 0;
pub const DEFAULT_BOLD: i32 = 1;
pub const DEFAULT_ITALIC: i32 = 2;
pub const DEFAULT_OUTLINE: i32 = 3;
pub const DEFAULT_SHADOW: i32 = 4;

/// `MKXPZ_FONT_TEXT` and `MKXPZ_FONT_LIST`.
pub const TEXT: usize = 256;
pub const LIST: usize = 512;

/// `MkxpzFontRequest`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Request {
    pub op: c_int,
    pub a: c_int,
    pub b: c_int,
    pub c: c_int,
    pub d: c_int,
    pub values: [f64; 4],
    pub data: *const c_void,
    pub length: usize,
    pub name: *const c_char,
}

/// `MkxpzFontReply`.
#[repr(C)]
pub struct Reply {
    pub handle: *mut c_void,
    pub flags: c_int,
    pub value: c_int,
    pub style: c_int,
    pub count: c_int,
    pub values: [f64; 2],
    pub text: [c_char; TEXT],
    pub list: [c_char; LIST],
}

impl Default for Reply {
    fn default() -> Self {
        Self {
            handle: ptr::null_mut(),
            flags: 0,
            value: 0,
            style: 0,
            count: 0,
            values: [0.0; 2],
            text: [0; TEXT],
            list: [0; LIST],
        }
    }
}

/// `MkxpzHostFonts`.
#[repr(C)]
pub struct HostFonts {
    run: unsafe extern "C" fn(*mut c_void, *const Request, *mut Reply) -> c_int,
    error: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    user: *mut c_void,
}

/// The table handed to the engine.
pub const HOST_FONTS: HostFonts = HostFonts {
    run,
    error,
    user: ptr::null_mut(),
};

/// What the engine keeps about one face: the fields `MKXPZ_TTF_FONT` held in
/// C++, so a pooled face is configured exactly as it used to be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Face {
    bold: bool,
    italic: bool,
    outline: i32,
}

impl Face {
    fn style(&self) -> Style {
        Style {
            bold: self.bold,
            italic: self.italic,
        }
    }
}

/// A `Font` object, as `FontPrivate` held it.
#[derive(Debug, Clone, PartialEq)]
struct Object {
    /// The name the object has, the first one the registry has a file for.
    name: String,
    size: i32,
    hires_mult: f32,
    bold: bool,
    italic: bool,
    outline: bool,
    shadow: bool,
    solid: bool,
    /// Faces already resolved for the plain and the outlined text.
    plain: usize,
    outlined: usize,
    /// The two `Color`s the object owns, as pointers (`FontPrivate`'s
    /// `colorTmp`/`outColorTmp`): clones of the class defaults, freed with the
    /// object.
    color_tmp: usize,
    out_color_tmp: usize,
    /// The two `Color`s Ruby reads as `#color` and `#out_color`: the `Tmp` pair
    /// until `init_dyn_attribs`, then clones that the Ruby `Color` objects own
    /// (so the object must not free them).
    color: usize,
    out_color: usize,
}

impl Default for Object {
    fn default() -> Self {
        Self {
            name: String::new(),
            size: 0,
            hires_mult: 1.0,
            bold: false,
            italic: false,
            outline: false,
            shadow: false,
            solid: false,
            plain: 0,
            outlined: 0,
            color_tmp: 0,
            out_color_tmp: 0,
            color: 0,
            out_color: 0,
        }
    }
}

/// A new host `Color` from its channels (`colorNew`): the normalised form is
/// `channel / 255`, derived as `Color#set` derives it.
fn new_color(channels: [f64; 4]) -> usize {
    Box::into_raw(Box::new(Color::new(channels))) as usize
}

/// A copy of a `Color` (`colorClone`): both forms, copied as they are, because
/// `channel / 255` is not the only normalised form a colour can hold.
fn clone_color(color: usize) -> usize {
    let source = color as *const Color;
    if source.is_null() {
        return 0;
    }
    // SAFETY: a live host Color; `Color` is `Copy`, so both forms are copied.
    unsafe { Box::into_raw(Box::new(*source)) as usize }
}

/// Releases a `Color` this module made (`colorDelete`).
fn destroy_color(color: usize) {
    if color != 0 {
        // SAFETY: a box `new_color` or `clone_color` made, released once.
        drop(unsafe { Box::from_raw(color as *mut Color) });
    }
}

/// `*color = *other` (`colorAssign`): the values, not the identity, so the
/// Ruby `Color` object that reads `#color` stays the same object.
fn assign_color(color: usize, other: usize) {
    if color == 0 || other == 0 {
        return;
    }
    // SAFETY: two live host Colors. The values from `other`, whose address may
    // equal `color`'s (`Color.default_color = Font#color` is defined).
    unsafe { *(color as *mut Color) = *(other as *const Color) };
}

/// `Font`'s four class-level `Color`s, as the C++ statics held them: made once,
/// on first use (`makeDefaults`), and never freed — process lifetime, like the
/// statics they replace.
struct DefaultColors {
    color_tmp: usize,
    out_color_tmp: usize,
    /// The pair Ruby reads through `Font.default_color` and the class ivar's
    /// `Color` objects; `init_default_dyn_attribs` replaces it with a clone.
    color: usize,
    out_color: usize,
}

impl DefaultColors {
    /// `makeDefaults`: white, and black at half alpha (the out colour).
    fn new() -> Self {
        let color_tmp = new_color([255.0, 255.0, 255.0, 255.0]);
        let out_color_tmp = new_color([0.0, 0.0, 0.0, 128.0]);
        Self {
            color_tmp,
            out_color_tmp,
            color: color_tmp,
            out_color: out_color_tmp,
        }
    }
}

/// `Font`'s statics.
#[derive(Debug, Clone, PartialEq)]
struct Defaults {
    name: String,
    size: i32,
    bold: bool,
    italic: bool,
    outline: bool,
    shadow: bool,
    /// `initialDefaultNames`, the array the binding hands to `Font.default_name`.
    names: Vec<String>,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            name: "Arial".into(),
            size: 22,
            bold: false,
            italic: false,
            outline: false,
            shadow: false,
            names: Vec::new(),
        }
    }
}

/// The registry, as `SharedFontStatePrivate` was.
#[derive(Default)]
struct Registry {
    /// Family to substituted family, from the config.
    subs: HashMap<String, String>,
    /// Family to the files "Fonts/" has for it.
    sets: HashMap<String, FontSet>,
    /// (family, requested size) to the pixels per em chosen for it. 0 means
    /// "not chosen yet", as upstream's default-constructed entry did.
    size_to_ppem: HashMap<(String, i32), i32>,
    /// (family, ppem) to the faces opened for it: plain, then outline.
    ppem_to_font: HashMap<(String, i32), [usize; 2]>,
    /// What each opened face was last configured with.
    faces: HashMap<usize, Face>,
    /// File path to its bytes, from the "Fonts/" scan.
    files: HashMap<String, Vec<u8>>,
    default_family: String,
    scale: f32,
    kerning: bool,
    hinting: i32,
    /// `Config::solidFonts`.
    solid: Vec<String>,
    /// The bundled fallback font's bytes.
    bundled: Vec<u8>,
}

impl Registry {
    fn new(scale: f32, kerning: bool, hinting: i32, solid: Vec<String>) -> Self {
        Self {
            scale,
            kerning,
            hinting,
            solid,
            bundled: BUNDLED_FONT.to_vec(),
            ..Self::default()
        }
    }

    /// font.cpp's `fontPresent`: the family, lowered and substituted, has a file.
    fn present(&self, name: &str) -> bool {
        let family = registry::lowercase(name);
        let family = self.subs.get(&family).cloned().unwrap_or(family);
        self.sets.get(&family).is_some_and(|set| !set.is_empty())
    }

    /// The bytes of the file a family resolves to (the bundled font for "").
    fn bytes_for(&self, family: &str) -> Option<&[u8]> {
        if family.is_empty() {
            return Some(&self.bundled);
        }
        let set = self.sets.get(family)?;
        let path = set.chosen();
        self.files.get(path).map(Vec::as_slice)
    }

    /// Opens a face and records its state.
    fn open(&mut self, bytes: &[u8], ppem: i32, kerning: bool) -> usize {
        let handle = open_handle(bytes, ppem, kerning) as usize;
        if handle != 0 {
            self.faces.insert(handle, Face::default());
        }
        handle
    }

    /// Applies a style and outline to a face, as `TTF_SetFontStyle` and
    /// `TTF_SetFontOutline` did, remembering them for the next comparison.
    fn configure(&mut self, handle: usize, face: Face) {
        let Some(current) = self.faces.get_mut(&handle) else {
            return;
        };
        if *current == face {
            return;
        }
        *current = face;
        if let Some(font) = face_mut(handle) {
            font.configure(face.style(), face.outline);
        }
    }

    /// font.cpp's `SharedFontState::getFont`.
    fn load(
        &mut self,
        name: &str,
        size: i32,
        hires_mult: f32,
        outline: i32,
    ) -> Result<usize, String> {
        let mut family = registry::lowercase(name);
        if family.is_empty() {
            family = self.default_family.clone();
        }
        if let Some(to) = self.subs.get(&family).cloned() {
            family = to;
        }
        let present = self.sets.get(&family).is_some_and(|set| !set.is_empty());
        if !present {
            /* Doesn't exist; use the built-in font. */
            family.clear();
        }

        let key = (family.clone(), size);
        let mut ppem = self.size_to_ppem.get(&key).copied().unwrap_or(0);
        if ppem != 0 {
            let mult = registry::with_hires(ppem, hires_mult);
            if let Some(group) = self.ppem_to_font.get(&(family.clone(), mult)).copied() {
                let font = group[usize::from(outline != 0)];
                if font != 0 {
                    if outline != 0 {
                        let mut face = self.faces.get(&font).copied().unwrap_or_default();
                        if face.outline != outline {
                            face.outline = outline;
                            self.configure(font, face);
                        }
                    }
                    return Ok(font);
                }
            }
        }

        let bytes = self
            .bytes_for(&family)
            .ok_or_else(|| format!("font file for {family:?} is gone"))?
            .to_vec();

        /* The host computes the Windows size from the font's tables: VDMX,
         * else calc_ppem_for_height. 0 means not scalable. */
        let windows_ppem = susanoo_font::windows_ppem(&bytes, size);
        if ppem == 0 {
            ppem = registry::ppem_for_size(windows_ppem, size, self.scale);
            self.size_to_ppem.insert(key.clone(), ppem);
        }
        let mult = registry::with_hires(ppem, hires_mult);
        let kerning = self.kerning;
        let font = self.open(&bytes, mult, kerning);
        if font == 0 {
            self.size_to_ppem.remove(&key);
            return Err(format!("cannot open {family:?} at {mult} px"));
        }

        let face = Face {
            bold: false,
            italic: false,
            outline: outline.max(0),
        };
        self.configure(font, face);
        /* The face is opened at the hinting the config asked for; the host
         * never hints, as RGSS does not. */
        let _ = self.hinting;
        let group = self.ppem_to_font.entry((family, mult)).or_insert([0; 2]);
        group[usize::from(outline != 0)] = font;
        Ok(font)
    }

    /// The bundled font at a pixel size, as `openBundled`.
    fn open_bundled(&mut self, size: i32) -> usize {
        let bytes = self.bundled.clone();
        self.open(&bytes, size, true)
    }
}

/// The face behind a handle, for the configuration calls.
fn face_mut(handle: usize) -> Option<&'static mut susanoo_font::Font> {
    if handle == 0 {
        return None;
    }
    /* SAFETY: handles come from `open_handle`, which boxes a `Font` and gives
     * ownership to the registry; the registry never closes them (upstream kept
     * pooled faces until termination either), and every use goes through the
     * state mutex. */
    Some(unsafe { &mut *(handle as *mut susanoo_font::Font) })
}

#[derive(Default)]
struct Fonts {
    registry: Registry,
    objects: HashMap<i32, Object>,
    next_id: i32,
    defaults: Defaults,
    /// The engine's default `Font` object (`SharedState::defaultFont`): the font
    /// a bitmap draws text with before it is given one. 0 until the engine
    /// makes it.
    default_object: i32,
    /// `Font`'s class-level colours, made on first use and never freed: the
    /// C++ statics outlived every `SharedState` (a new game reset the integer
    /// defaults through `DEFAULTS_INIT`, not the colours).
    default_colors: Option<DefaultColors>,
}

/// The engine's registry and objects. One game per process, and every call
/// comes from the game thread; the mutex keeps the entry points safe anyway.
static STATE: LazyLock<Mutex<Fonts>> = LazyLock::new(|| Mutex::new(Fonts::default()));

thread_local! {
    static LAST_ERROR: std::cell::RefCell<CString> =
        std::cell::RefCell::new(c"font: no entry yet".into());
}

fn set_error(message: &str) {
    LAST_ERROR.with(|slot| {
        let text = CString::new(message.replace('\0', " ")).unwrap_or_default();
        *slot.borrow_mut() = text;
    });
}

fn fail<T>(message: &str) -> Result<T, String> {
    Err(message.to_string())
}

/// The bytes behind a request's `data`, when it has any.
///
/// # Safety
/// `request.data` must point to `request.length` readable bytes, or be null.
unsafe fn data<'a>(request: &Request) -> &'a [u8] {
    if request.data.is_null() || request.length == 0 {
        return &[];
    }
    /* SAFETY: the caller passes `length` readable bytes (see above). */
    unsafe { std::slice::from_raw_parts(request.data.cast::<u8>(), request.length) }
}

/// The string behind a request's `name`, when it has one.
///
/// # Safety
/// `request.name` must be a NUL-terminated string, or null.
unsafe fn name<'a>(request: &Request) -> &'a str {
    if request.name.is_null() {
        return "";
    }
    /* SAFETY: the caller passes a NUL-terminated string (see above). */
    unsafe { CStr::from_ptr(request.name) }
        .to_str()
        .unwrap_or("")
}

/// NUL-separated names, as the engine packs a Ruby Array of Strings.
fn split_names(data: &[u8]) -> Vec<String> {
    data.split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

/// Writes a string into a fixed buffer, truncated on a character boundary.
fn write_text(buffer: &mut [c_char], value: &str) {
    let room = buffer.len().saturating_sub(1);
    let mut length = value.len().min(room);
    while length > 0 && !value.is_char_boundary(length) {
        length -= 1;
    }
    for (slot, byte) in buffer.iter_mut().zip(&value.as_bytes()[..length]) {
        *slot = *byte as c_char;
    }
}

/// Writes NUL-separated names into the reply's list; sets the count.
fn write_list(buffer: &mut [c_char], names: &[String]) -> i32 {
    let mut used = 0;
    let mut count = 0;
    for name in names {
        let bytes = name.as_bytes();
        if used + bytes.len() + 1 > buffer.len() {
            break;
        }
        for byte in bytes {
            buffer[used] = *byte as c_char;
            used += 1;
        }
        buffer[used] = 0;
        used += 1;
        count += 1;
    }
    count
}

fn style_bits(object: &Object) -> i32 {
    let mut bits = 0;
    if object.bold {
        bits |= STYLE_BOLD;
    }
    if object.italic {
        bits |= STYLE_ITALIC;
    }
    if object.outline {
        bits |= STYLE_OUTLINE;
    }
    if object.shadow {
        bits |= STYLE_SHADOW;
    }
    if object.solid {
        bits |= STYLE_SOLID;
    }
    bits
}

/// `Font::setName` and `Font::setDefaultName`: the pick, then the solid flag.
fn pick_names(registry: &Registry, names: &[String], current: &str) -> registry::Picked {
    registry::pick_existing_name(names, current, |candidate| registry.present(candidate))
}

impl Fonts {
    fn object(&mut self, request: &Request) -> Result<&mut Object, String> {
        self.objects
            .get_mut(&request.a)
            .ok_or_else(|| format!("no Font object {}", request.a))
    }

    /// `makeDefaults`: the class-level colours, made on first use.
    fn default_colors(&mut self) -> &mut DefaultColors {
        self.default_colors.get_or_insert_with(DefaultColors::new)
    }

    /// `new Font(size)`: a new object, with its two colours cloned from the
    /// class defaults the object would copy (`FontPrivate`'s constructor).
    fn create_object(&mut self, size: i32) -> i32 {
        let size = if size != 0 { size } else { self.defaults.size };
        let (bold, italic, outline, shadow) = (
            self.defaults.bold,
            self.defaults.italic,
            self.defaults.outline,
            self.defaults.shadow,
        );
        let defaults = self.default_colors();
        let color_tmp = clone_color(defaults.color);
        let out_color_tmp = clone_color(defaults.out_color);
        self.next_id += 1;
        let id = self.next_id;
        let object = Object {
            size,
            hires_mult: 1.0,
            bold,
            italic,
            outline,
            shadow,
            color_tmp,
            out_color_tmp,
            color: color_tmp,
            out_color: out_color_tmp,
            ..Object::default()
        };
        self.objects.insert(id, object);
        id
    }

    /// `new Font(other)` (the copy constructor): the attributes and a copy of
    /// the colours the other object holds. A refusal is `None`.
    fn clone_object(&mut self, source: i32) -> Option<i32> {
        let source = self.objects.get(&source)?.clone();
        let color_tmp = clone_color(source.color);
        let out_color_tmp = clone_color(source.out_color);
        self.next_id += 1;
        let id = self.next_id;
        let object = Object {
            color_tmp,
            out_color_tmp,
            color: color_tmp,
            out_color: out_color_tmp,
            ..source
        };
        self.objects.insert(id, object);
        Some(id)
    }

    /// `delete font`: the host object goes, and the two colours it owns. The
    /// pair Ruby reads is the `Tmp` pair or the Ruby `Color` objects' own, so it
    /// is never freed here.
    fn destroy_object(&mut self, id: i32) {
        if self.default_object == id {
            self.default_object = 0;
        }
        let Some(object) = self.objects.remove(&id) else {
            return;
        };
        destroy_color(object.color_tmp);
        destroy_color(object.out_color_tmp);
    }

    /// A new registry (`CREATE`): the Font objects of the old one go with it,
    /// as the old VM's `ruby_cleanup` destroyed them. Their own colour pair is
    /// released here; the clones a Ruby `Color` object owned are that object's.
    fn clear_objects(&mut self) {
        for (_, object) in self.objects.drain() {
            destroy_color(object.color_tmp);
            destroy_color(object.out_color_tmp);
        }
    }

    /// `*object = *other` (`Font::operator=`): the attributes, and the colours'
    /// values copied into the ones `object` already holds.
    fn assign_object(&mut self, object: i32, other: i32) {
        let Some(source) = self.objects.get(&other).cloned() else {
            return;
        };
        let Some(target) = self.objects.get_mut(&object) else {
            return;
        };
        /* font.cpp's `FontPrivate::operator=`: the attributes, and the faces
         * only when the size and the name did not change. */
        if target.size != source.size || target.name != source.name {
            target.plain = 0;
            target.outlined = 0;
        }
        if target.hires_mult == source.hires_mult {
            if target.plain == 0 {
                target.plain = source.plain;
            }
            if target.outlined == 0 {
                target.outlined = source.outlined;
            }
        }
        target.name = source.name;
        target.size = source.size;
        target.bold = source.bold;
        target.italic = source.italic;
        target.outline = source.outline;
        target.shadow = source.shadow;
        target.solid = source.solid;
        assign_color(target.color, source.color);
        assign_color(target.out_color, source.out_color);
    }

    /// The `Color` the object reads as `#color` (`out_color` false) or
    /// `#out_color`: a live host pointer, or `None` for a font that has none.
    fn object_color(&self, id: i32, out_color: bool) -> Option<usize> {
        let object = self.objects.get(&id)?;
        let color = if out_color {
            object.out_color
        } else {
            object.color
        };
        (color != 0).then_some(color)
    }

    /// `Font#color=` and `#out_color=`: the values copied into the object's own
    /// colour, so the `Color` object Ruby holds is unchanged.
    fn set_object_color(&mut self, id: i32, out_color: bool, color: usize) {
        let Some(object) = self.objects.get_mut(&id) else {
            return;
        };
        let target = if out_color {
            object.out_color
        } else {
            object.color
        };
        assign_color(target, color);
    }

    /// `Font::initDynAttribs`: the colours Ruby reads become clones of the
    /// object's `Tmp` pair (the Ruby `Color` objects own the clones).
    fn init_dyn_attribs(&mut self, id: i32, rgss_version: i32) {
        let Some(object) = self.objects.get_mut(&id) else {
            return;
        };
        object.color = clone_color(object.color_tmp);
        if rgss_version >= 3 {
            object.out_color = clone_color(object.out_color_tmp);
        }
    }

    /// `Font::initDefaultDynAttribs`: the class-level colours Ruby reads become
    /// clones of the process-lifetime pair.
    fn init_default_dyn_attribs(&mut self, rgss_version: i32) {
        let defaults = self.default_colors();
        defaults.color = clone_color(defaults.color_tmp);
        if rgss_version >= 3 {
            defaults.out_color = clone_color(defaults.out_color_tmp);
        }
    }

    /// The class-level colour Ruby reads (`Font.default_color`, and the out
    /// colour from RGSS3).
    fn class_color(&mut self, out_color: bool) -> Option<usize> {
        let defaults = self.default_colors();
        let color = if out_color {
            defaults.out_color
        } else {
            defaults.color
        };
        (color != 0).then_some(color)
    }

    /// `Font.default_color=`: the values copied into that colour, in place.
    fn set_class_color(&mut self, out_color: bool, color: usize) {
        let defaults = self.default_colors();
        let target = if out_color {
            defaults.out_color
        } else {
            defaults.color
        };
        assign_color(target, color);
    }

    /// An object's `STYLE_*` bits (`Font#bold` and the rest).
    fn style_of(&self, id: i32) -> Result<i32, String> {
        let object = self
            .objects
            .get(&id)
            .ok_or_else(|| format!("no Font object {id}"))?;
        Ok(style_bits(object))
    }

    /// font.cpp's `Font::setHiresMult`: the multiplier, and the faces dropped
    /// when it changes. false when it did not change.
    fn set_hires_mult(&mut self, id: i32, mult: f32) -> Result<bool, String> {
        let object = self
            .objects
            .get_mut(&id)
            .ok_or_else(|| format!("no Font object {id}"))?;
        if object.hires_mult == mult {
            return Ok(false);
        }
        object.hires_mult = mult;
        object.plain = 0;
        object.outlined = 0;
        Ok(true)
    }

    /// font.cpp's `Font::getFaceHandle`: the face, configured for this object.
    fn resolve(&mut self, id: i32, outline: i32) -> Result<usize, String> {
        let (name, size, hires, bold, italic, solid) = {
            let object = self
                .objects
                .get(&id)
                .ok_or_else(|| format!("no Font object {id}"))?;
            (
                object.name.clone(),
                object.size,
                object.hires_mult,
                object.bold,
                object.italic,
                object.solid,
            )
        };
        let _ = solid;
        let outlined = outline != 0;
        let cached = {
            let object = self.objects.get(&id).expect("checked above");
            if outlined {
                object.outlined
            } else {
                object.plain
            }
        };
        let font = if cached != 0 {
            cached
        } else {
            let font = self.registry.load(&name, size, hires, outline)?;
            if let Some(object) = self.objects.get_mut(&id) {
                if outlined {
                    object.outlined = font;
                } else {
                    object.plain = font;
                }
            }
            font
        };
        let face = Face {
            bold,
            italic,
            outline: if outlined {
                outline.max(0)
            } else {
                self.registry
                    .faces
                    .get(&font)
                    .map(|face| face.outline)
                    .unwrap_or(0)
            },
        };
        self.registry.configure(font, face);
        Ok(font)
    }

    fn execute(&mut self, request: &Request, reply: &mut Reply) -> Result<(), String> {
        /* SAFETY: the request's pointers follow the ABI (see `data`/`name`). */
        let bytes = unsafe { data(request) };
        /* SAFETY: as above. */
        let name = unsafe { name(request) };
        match request.op {
            op::CREATE => {
                let solid = split_names(bytes);
                let mut scale = request.values[0] as f32;
                if scale < 0.1 {
                    /* SharedFontState's guard against a nonsense config. */
                    scale = 1.0;
                }
                self.registry = Registry::new(scale, request.a != 0, request.b, solid);
                self.clear_objects();
                self.defaults = Defaults::default();
            }
            op::ADD_SUBSTITUTION => {
                let parts = split_names(bytes);
                if let [from, to] = parts.as_slice() {
                    self.registry
                        .subs
                        .insert(registry::lowercase(from), to.clone());
                }
            }
            op::ADD_FILE => {
                let path = name.to_string();
                self.registry.files.insert(path.clone(), bytes.to_vec());
                /* font.cpp's initFontSetCB: the plain names, then the SFNT
                 * records, each family a set of a 'Regular' and one other. */
                let Some((family, style)) = susanoo_font::family_style(bytes) else {
                    return Ok(());
                };
                let style = String::from_utf8_lossy(&style).into_owned();
                let family = registry::lowercase(&String::from_utf8_lossy(&family));
                self.registry
                    .sets
                    .entry(family)
                    .or_default()
                    .add(&style, &path);
                /* The SFNT name records, grouped as the FreeType loop did. */
                for entry in susanoo_font::sfnt_names(bytes).unwrap_or_default() {
                    if entry.family.is_empty() {
                        continue;
                    }
                    let family = registry::lowercase(&String::from_utf8_lossy(&entry.family));
                    let style = String::from_utf8_lossy(&entry.subfamily).into_owned();
                    self.registry
                        .sets
                        .entry(family)
                        .or_default()
                        .add_sfnt(&style, &path);
                }
            }
            op::SET_DEFAULT_FAMILY => self.registry.default_family = name.to_string(),
            op::PRESENT => {
                if self.registry.present(name) {
                    reply.flags |= FLAG_FOUND;
                }
            }
            op::LOAD => {
                let font =
                    self.registry
                        .load(name, request.a, request.values[0] as f32, request.b)?;
                reply.handle = font as *mut c_void;
            }
            op::BUNDLED => {
                let font = self.registry.open_bundled(request.a);
                if font != 0 {
                    reply.handle = font as *mut c_void;
                }
            }
            op::OBJECT_CREATE => {
                let id = self.create_object(request.a);
                reply.value = id;
                reply.flags |= FLAG_FOUND;
            }
            op::OBJECT_CLONE => {
                /* A copy keeps the faces the original resolved, as the C++
                 * copy constructor did. */
                let id = self
                    .clone_object(request.a)
                    .ok_or_else(|| format!("no Font object {}", request.a))?;
                reply.value = id;
                reply.flags |= FLAG_FOUND;
            }
            op::OBJECT_FREE => {
                self.destroy_object(request.a);
            }
            op::OBJECT_SET_DEFAULT => {
                self.default_object = request.a;
            }
            op::OBJECT_COLOR => {
                let color = self
                    .object_color(request.a, request.b != 0)
                    .ok_or_else(|| format!("no colour for Font object {}", request.a))?;
                reply.handle = color as *mut c_void;
            }
            op::OBJECT_SET_NAMES => {
                let names = split_names(bytes);
                let current = self.object(request)?.name.clone();
                let picked = pick_names(&self.registry, &names, &current);
                let solids = self.registry.solid.clone();
                let object = self.object(request)?;
                if let Some(name) = &picked.name {
                    object.name = name.clone();
                    object.plain = 0;
                    object.outlined = 0;
                    reply.flags |= FLAG_CHANGED;
                }
                object.solid = !object.name.is_empty() && registry::is_solid(&object.name, &solids);
                write_text(&mut reply.text, &object.name);
                reply.count = write_list(&mut reply.list, &picked.missing);
            }
            op::OBJECT_SET_SIZE => {
                let check = request.c != 0;
                let object = self.object(request)?;
                if object.size == request.b {
                    return Ok(());
                }
                if (request.b < 6 || request.b > 96) && check {
                    reply.flags |= FLAG_ILLEGAL;
                    return Ok(());
                }
                object.size = request.b;
                object.plain = 0;
                object.outlined = 0;
                reply.flags |= FLAG_CHANGED;
            }
            op::OBJECT_SET_HIRES => {
                let changed = self.set_hires_mult(request.a, request.values[0] as f32)?;
                if changed {
                    reply.flags |= FLAG_CHANGED;
                }
            }
            op::OBJECT_STATE => {
                let object = self.object(request)?;
                reply.value = object.size;
                reply.values[0] = object.hires_mult as f64;
                reply.style = style_bits(object);
            }
            op::OBJECT_SET_FLAG => {
                let set = request.c != 0;
                let object = self.object(request)?;
                match request.b {
                    STYLE_BOLD => object.bold = set,
                    STYLE_ITALIC => object.italic = set,
                    STYLE_OUTLINE => object.outline = set,
                    STYLE_SHADOW => object.shadow = set,
                    other => return fail(&format!("no Font style bit {other}")),
                }
            }
            op::OBJECT_RESOLVE => {
                let font = self.resolve(request.a, request.b)?;
                reply.handle = font as *mut c_void;
            }
            op::DEFAULTS_INIT => {
                let defaults = registry::init_defaults(request.a);
                let picked = pick_names(&self.registry, &defaults.names, &self.defaults.name);
                self.defaults.names = defaults.names;
                self.defaults.size = defaults.size;
                self.defaults.outline = defaults.outline;
                self.defaults.shadow = defaults.shadow;
                if let Some(name) = picked.name {
                    self.defaults.name = name;
                }
                reply.count = write_list(&mut reply.list, &self.defaults.names);
            }
            op::DEFAULTS_GET => match request.a {
                DEFAULT_SIZE => reply.value = self.defaults.size,
                DEFAULT_BOLD => reply.value = i32::from(self.defaults.bold),
                DEFAULT_ITALIC => reply.value = i32::from(self.defaults.italic),
                DEFAULT_OUTLINE => reply.value = i32::from(self.defaults.outline),
                DEFAULT_SHADOW => reply.value = i32::from(self.defaults.shadow),
                other => return fail(&format!("no Font default {other}")),
            },
            op::DEFAULTS_SET => {
                let set = request.b != 0;
                match request.a {
                    DEFAULT_SIZE => self.defaults.size = request.b,
                    DEFAULT_BOLD => self.defaults.bold = set,
                    DEFAULT_ITALIC => self.defaults.italic = set,
                    DEFAULT_OUTLINE => self.defaults.outline = set,
                    DEFAULT_SHADOW => self.defaults.shadow = set,
                    other => return fail(&format!("no Font default {other}")),
                }
            }
            op::DEFAULTS_SET_NAMES => {
                let names = split_names(bytes);
                let current = self.defaults.name.clone();
                let picked = pick_names(&self.registry, &names, &current);
                if let Some(name) = picked.name {
                    self.defaults.name = name;
                    reply.flags |= FLAG_CHANGED;
                }
                write_text(&mut reply.text, &self.defaults.name);
                reply.count = write_list(&mut reply.list, &picked.missing);
            }
            op::OBJECT_COPY => {
                self.assign_object(request.a, request.b);
            }
            op::DOES_EXIST => {
                if self.registry.present(name) {
                    reply.flags |= FLAG_FOUND;
                }
            }
            other => return fail(&format!("unknown font op {other}")),
        }
        Ok(())
    }
}

/// # Safety
/// `request` and `reply` must be valid for the call; the pointers inside follow
/// the ABI.
unsafe extern "C" fn run(_user: *mut c_void, request: *const Request, reply: *mut Reply) -> c_int {
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        if request.is_null() || reply.is_null() {
            return Err("null request or reply".to_string());
        }
        /* SAFETY: the caller passes valid packets (see above). */
        let (request, reply) = unsafe { (&*request, &mut *reply) };
        let mut state = STATE
            .lock()
            .map_err(|_| "font state is poisoned".to_string())?;
        state.execute(request, reply)
    }));
    match outcome {
        Ok(Ok(())) => 0,
        Ok(Err(message)) => {
            set_error(&message);
            1
        }
        Err(_) => {
            set_error("panic in the font registry");
            1
        }
    }
}

/// # Safety
/// The returned pointer is valid until the next call on this thread.
unsafe extern "C" fn error(_user: *mut c_void) -> *const c_char {
    LAST_ERROR.with(|slot| slot.borrow().as_ptr())
}

/// The `Font` objects a bitmap's text draws with, for `bitmap_marshal`.
///
/// `Bitmap::drawText` and `Bitmap::textSize` name their `Font` objects and
/// this answers with the style bits, the multiplier and the faces; the
/// facade no longer copies the getters into a text packet.
///
/// The bitmap host calls this with its own object map locked; this module
/// never calls into it, so the two locks are always taken in this order.
pub(crate) struct ObjectFonts;

impl crate::bitmap_marshal::FontSource for ObjectFonts {
    fn style(&self, object: i32) -> Result<i32, String> {
        let state = STATE
            .lock()
            .map_err(|_| "font state is poisoned".to_string())?;
        state.style_of(object)
    }

    fn set_hires_mult(&self, object: i32, mult: f32) -> Result<(), String> {
        let mut state = STATE
            .lock()
            .map_err(|_| "font state is poisoned".to_string())?;
        state.set_hires_mult(object, mult)?;
        Ok(())
    }

    fn face(&self, object: i32, outline: i32) -> Result<usize, String> {
        let mut state = STATE
            .lock()
            .map_err(|_| "font state is poisoned".to_string())?;
        state.resolve(object, outline)
    }
}

/// The registry as the Ruby `Font` methods reach it (`susanoo_ruby::font`).
///
/// Each method sends the packet `font.cpp` sent for the same operation (the same
/// op, fields and flags), to the state above, without the C table: the Ruby
/// flags map to the host's style bits and defaults fields here, and the names
/// the host has no file for are reported here.
pub struct RubyFonts;

/// The registry the engine's Font methods use, installed at startup.
pub static RUBY_FONTS: RubyFonts = RubyFonts;

/// The engine's own default `Font` object id (`SharedState::defaultFont`): what
/// a bitmap draws text with before it is given a font of its own. 0 before the
/// engine made it (a text packet of a bitmap that never got a `Font` would then
/// name font 0, which the registry does not have — the C++ drew with the
/// engine's default font, registered here by `MKXPZ_FONT_OBJECT_SET_DEFAULT`).
pub fn default_object() -> i32 {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .default_object
}

/// `MKXPZ_FONT_STYLE_*` of a Ruby flag (`Font#bold`, `#italic`, `#shadow`,
/// `#outline`).
fn style_bit(which: Flag) -> i32 {
    match which {
        Flag::Bold => STYLE_BOLD,
        Flag::Italic => STYLE_ITALIC,
        Flag::Shadow => STYLE_SHADOW,
        Flag::Outline => STYLE_OUTLINE,
    }
}

/// `MKXPZ_FONT_DEFAULT_*` of a Ruby flag (`Font.default_bold`, and the others).
fn default_field(which: Flag) -> i32 {
    match which {
        Flag::Bold => DEFAULT_BOLD,
        Flag::Italic => DEFAULT_ITALIC,
        Flag::Shadow => DEFAULT_SHADOW,
        Flag::Outline => DEFAULT_OUTLINE,
    }
}

/// A packet with only its operation set.
fn packet(op: i32) -> Request {
    Request {
        op,
        a: 0,
        b: 0,
        c: 0,
        d: 0,
        values: [0.0; 4],
        data: ptr::null(),
        length: 0,
        name: ptr::null(),
    }
}

/// Runs one packet against the state, as `run` does, and returns its reply.
/// The failure is the host's message, which the C++ re-raised as `HostError`.
fn send(request: &Request) -> Result<Reply, FontFailure> {
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| -> Result<Reply, String> {
        let mut reply = Reply::default();
        let mut state = STATE
            .lock()
            .map_err(|_| "font state is poisoned".to_string())?;
        state.execute(request, &mut reply)?;
        Ok(reply)
    }));
    match outcome {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(message)) => Err(FontFailure::Host(message)),
        Err(_) => Err(FontFailure::Host("panic in the font registry".to_string())),
    }
}

/// `SharedFontState`'s constructor: the registry the engine's configuration
/// asks for (the scale, the kerning, the hinting and the solid families) and
/// its substitutions. The host owns the configuration, so the start gives it
/// here, where the C++ passed it in.
pub(crate) fn create_registry(
    scale: f64,
    kerning: bool,
    hinting: i32,
    solid: &[Vec<u8>],
    substitutions: &[Vec<u8>],
) -> Result<(), String> {
    let packed = pack_names(solid);
    let mut request = packet(op::CREATE);
    request.a = i32::from(kerning);
    request.b = hinting;
    request.values[0] = scale;
    request.data = packed.as_ptr().cast();
    request.length = packed.len();
    send_plain(&request)?;

    for substitution in substitutions {
        let Some(separator) = substitution.iter().position(|&byte| byte == b'>') else {
            continue;
        };
        let mut both = substitution[..separator].to_vec();
        both.push(0);
        both.extend_from_slice(&substitution[separator + 1..]);
        let mut request = packet(op::ADD_SUBSTITUTION);
        request.data = both.as_ptr().cast();
        request.length = both.len();
        send_plain(&request)?;
    }
    Ok(())
}

/// The bytes of one "Fonts/" file, as `SharedFontState::initFontSetCB` handed
/// them to the registry.
pub(crate) fn add_file(name: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Ok(());
    }
    let name = CString::new(name.replace('\0', " ")).unwrap_or_default();
    let mut request = packet(op::ADD_FILE);
    request.data = bytes.as_ptr().cast();
    request.length = bytes.len();
    request.name = name.as_ptr();
    send_plain(&request).map(|_reply| ())
}

/// `Font::initDefaults`: the class defaults of an RGSS version.
pub(crate) fn init_defaults(rgss_version: i32) -> Result<(), String> {
    let mut request = packet(op::DEFAULTS_INIT);
    request.a = rgss_version;
    send_plain(&request).map(|_reply| ())
}

/// The engine's own default `Font` object, made and registered as the one a
/// bitmap without a font of its own draws with (`SharedState::defaultFont`).
pub(crate) fn create_default_object() -> Result<i32, String> {
    let mut request = packet(op::OBJECT_CREATE);
    request.a = 0;
    let reply = send_plain(&request)?;
    if reply.flags & FLAG_FOUND == 0 || reply.value == 0 {
        return Err("the host made no default Font object".to_string());
    }
    let mut request = packet(op::OBJECT_SET_DEFAULT);
    request.a = reply.value;
    send_plain(&request)?;
    Ok(reply.value)
}

/// One packet, with the host's message as the error.
fn send_plain(request: &Request) -> Result<Reply, String> {
    match send(request) {
        Ok(reply) => Ok(reply),
        Err(FontFailure::Host(message)) => Err(message),
        Err(other) => Err(format!("the font registry failed: {other:?}")),
    }
}

/// The names as the packet carries them: each followed by a NUL.
fn pack_names(names: &[Vec<u8>]) -> Vec<u8> {
    let mut packed = Vec::new();
    for name in names {
        packed.extend_from_slice(name);
        packed.push(0);
    }
    packed
}

/// The names a reply carries back, as `unpack` read them.
fn names_of(reply: &Reply) -> Vec<String> {
    let list: Vec<u8> = reply.list.iter().map(|&byte| byte as u8).collect();
    let mut names = Vec::new();
    let mut at = 0;
    for _ in 0..reply.count.max(0) {
        if at >= list.len() {
            break;
        }
        let rest = &list[at..];
        let end = rest
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(rest.len());
        names.push(String::from_utf8_lossy(&rest[..end]).into_owned());
        at += end + 1;
    }
    names
}

/// The log lines for names the registry has no file for. The C++ wrote them
/// with `Debug`, which puts a space after each word, so each ends in one.
fn report_missing(missing: &[String]) {
    for (index, name) in missing.iter().enumerate() {
        let kind = if index == 0 { "Primary" } else { "Fallback" };
        crate::host::log(&format!("{kind} font not found: {name} "));
    }
}

impl susanoo_ruby::font::FontRegistry for RubyFonts {
    fn set_name(&self, object: i32, names: &[Vec<u8>]) -> Result<(), FontFailure> {
        let packed = pack_names(names);
        let mut request = packet(op::OBJECT_SET_NAMES);
        request.a = object;
        request.data = packed.as_ptr().cast();
        request.length = packed.len();
        let reply = send(&request)?;
        report_missing(&names_of(&reply));
        Ok(())
    }

    fn size(&self, object: i32) -> Result<i32, FontFailure> {
        let mut request = packet(op::OBJECT_STATE);
        request.a = object;
        Ok(send(&request)?.value)
    }

    fn set_size(&self, object: i32, value: i32) -> Result<(), FontFailure> {
        // Ruby always checks the range (`Font#size=` never passes checkIllegal 0).
        let mut request = packet(op::OBJECT_SET_SIZE);
        request.a = object;
        request.b = value;
        request.c = 1;
        if send(&request)?.flags & FLAG_ILLEGAL != 0 {
            return Err(FontFailure::Illegal);
        }
        Ok(())
    }

    fn flag(&self, object: i32, which: Flag) -> Result<bool, FontFailure> {
        let mut request = packet(op::OBJECT_STATE);
        request.a = object;
        Ok(send(&request)?.style & style_bit(which) != 0)
    }

    fn set_flag(&self, object: i32, which: Flag, value: bool) -> Result<(), FontFailure> {
        let mut request = packet(op::OBJECT_SET_FLAG);
        request.a = object;
        request.b = style_bit(which);
        request.c = i32::from(value);
        send(&request)?;
        Ok(())
    }

    fn default_size(&self) -> Result<i32, FontFailure> {
        let mut request = packet(op::DEFAULTS_GET);
        request.a = DEFAULT_SIZE;
        Ok(send(&request)?.value)
    }

    fn set_default_size(&self, value: i32) -> Result<(), FontFailure> {
        let mut request = packet(op::DEFAULTS_SET);
        request.a = DEFAULT_SIZE;
        request.b = value;
        send(&request)?;
        Ok(())
    }

    fn default_flag(&self, which: Flag) -> Result<bool, FontFailure> {
        let mut request = packet(op::DEFAULTS_GET);
        request.a = default_field(which);
        Ok(send(&request)?.value != 0)
    }

    fn set_default_flag(&self, which: Flag, value: bool) -> Result<(), FontFailure> {
        let mut request = packet(op::DEFAULTS_SET);
        request.a = default_field(which);
        request.b = i32::from(value);
        send(&request)?;
        Ok(())
    }

    fn set_default_name(&self, names: &[Vec<u8>]) -> Result<(), FontFailure> {
        let packed = pack_names(names);
        let mut request = packet(op::DEFAULTS_SET_NAMES);
        request.data = packed.as_ptr().cast();
        request.length = packed.len();
        let reply = send(&request)?;
        report_missing(&names_of(&reply));
        Ok(())
    }

    fn does_exist(&self, name: &[u8]) -> Result<bool, FontFailure> {
        // The host reads a family as UTF-8, and anything else as no family.
        let text = std::str::from_utf8(name).unwrap_or("");
        let family = CString::new(text).unwrap_or_default();
        let mut request = packet(op::DOES_EXIST);
        request.name = family.as_ptr();
        Ok(send(&request)?.flags & FLAG_FOUND != 0)
    }

    fn create_object(&self, size: i32) -> Option<i32> {
        let mut request = packet(op::OBJECT_CREATE);
        request.a = size;
        let reply = send(&request).ok()?;
        (reply.flags & FLAG_FOUND != 0).then_some(reply.value)
    }

    fn clone_object(&self, source: i32) -> Option<i32> {
        let mut request = packet(op::OBJECT_CLONE);
        request.a = source;
        let reply = send(&request).ok()?;
        (reply.flags & FLAG_FOUND != 0).then_some(reply.value)
    }

    fn assign_object(&self, object: i32, other: i32) {
        let mut request = packet(op::OBJECT_COPY);
        request.a = object;
        request.b = other;
        let _ = send(&request);
    }

    fn destroy_object(&self, object: i32) {
        let mut request = packet(op::OBJECT_FREE);
        request.a = object;
        let _ = send(&request);
    }

    fn color(&self, object: i32, out_color: bool) -> Option<Handle> {
        let mut request = packet(op::OBJECT_COLOR);
        request.a = object;
        request.b = i32::from(out_color);
        let reply = send(&request).ok()?;
        // SAFETY: the reply's handle is a live host Color, owned by the Font
        // object (or by the Ruby Color object it gave it to).
        unsafe { Handle::from_raw(Kind::Color, reply.handle) }
    }

    fn set_color(&self, object: i32, out_color: bool, color: Handle) {
        let mut state = match STATE.lock() {
            Ok(state) => state,
            Err(_) => return,
        };
        // SAFETY: the handle is a live host Color for the call (the Ruby Color
        // object owns it).
        state.set_object_color(object, out_color, unsafe { color.raw() } as usize);
    }

    fn init_dyn_attribs(&self, object: i32, rgss_version: i32) {
        if let Ok(mut state) = STATE.lock() {
            state.init_dyn_attribs(object, rgss_version);
        }
    }

    fn default_color(&self, out_color: bool) -> Option<Handle> {
        let mut state = STATE.lock().ok()?;
        let color = state.class_color(out_color)?;
        // SAFETY: the class-level colour is process-lifetime (see `Defaults`).
        unsafe { Handle::from_raw(Kind::Color, color as *mut c_void) }
    }

    fn set_default_color(&self, out_color: bool, color: Handle) {
        let mut state = match STATE.lock() {
            Ok(state) => state,
            Err(_) => return,
        };
        // SAFETY: as in `set_color`.
        state.set_class_color(out_color, unsafe { color.raw() } as usize);
    }

    fn init_default_dyn_attribs(&self, rgss_version: i32) {
        if let Ok(mut state) = STATE.lock() {
            state.init_default_dyn_attribs(rgss_version);
        }
    }

    fn initial_default_names(&self) -> Vec<String> {
        match STATE.lock() {
            Ok(state) => state.defaults.names.clone(),
            Err(_) => Vec::new(),
        }
    }
}

/// `System.default_font_family=`: `SharedFontState`'s default family, the field
/// the `MKXPZ_FONT_SET_DEFAULT_FAMILY` request writes. The Ruby `System` module
/// is Rust's now (`ruby_host.rs`), so it sets the field here instead of sending
/// the packet the engine's C++ binding sent.
pub(crate) fn set_default_family(name: &str) {
    let mut state = match STATE.lock() {
        Ok(state) => state,
        Err(_) => return,
    };
    state.registry.default_family = name.to_string();
}

#[cfg(test)]
#[path = "font_host_tests.rs"]
mod tests;
