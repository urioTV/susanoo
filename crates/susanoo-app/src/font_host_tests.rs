//! The font registry and Font objects, exercised through the packet ABI the
//! engine calls: what a family resolves to, the size to ppem decision, the
//! name picks, the statics and the per-object faces.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;

use susanoo_ruby::font::{Flag, FontFailure, FontRegistry};

use crate::font_host::{
    self, DEFAULT_BOLD, DEFAULT_ITALIC, DEFAULT_OUTLINE, DEFAULT_SHADOW, DEFAULT_SIZE,
    FLAG_CHANGED, FLAG_FOUND, FLAG_ILLEGAL, HOST_FONTS, RUBY_FONTS, Reply, Request, STYLE_BOLD,
    STYLE_ITALIC, STYLE_OUTLINE, STYLE_SHADOW, STYLE_SOLID, TEXT, op,
};

/// The bundled fallback font, the same file the engine hands over.
const BUNDLED: &[u8] = include_bytes!("../../../runtime/fonts/liberation.ttf");

/// The state is one per process, as in the engine; the tests take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn take_turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn no_user() -> *mut c_void {
    ptr::null_mut()
}

/// One request through the table, as the engine makes it.
fn call(request: Request) -> Reply {
    let mut reply = Reply::default();
    // SAFETY: the packets are valid for the call and the table is 'static.
    let status = unsafe { (HOST_FONTS.run)(no_user(), &request, &mut reply) };
    assert_eq!(status, 0, "host error: {}", error());
    reply
}

fn error() -> String {
    // SAFETY: the pointer lives on this thread.
    unsafe { CStr::from_ptr((HOST_FONTS.error)(no_user())) }
        .to_string_lossy()
        .into_owned()
}

fn blank() -> Request {
    Request {
        op: 0,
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

/// A NUL-separated name pack, kept alive for the call.
fn packed(names: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for name in names {
        out.extend_from_slice(name.as_bytes());
        out.push(0);
    }
    out
}

fn with_data(mut request: Request, bytes: &[u8]) -> Request {
    request.data = bytes.as_ptr().cast();
    request.length = bytes.len();
    request
}

fn with_name(mut request: Request, text: &CString) -> Request {
    request.name = text.as_ptr();
    request
}

/// A fresh registry with the bundled font installed under a family name.
fn registry(scale: f32, kerning: bool) -> Vec<u8> {
    let mut create = blank();
    create.op = op::CREATE;
    create.a = i32::from(kerning);
    create.values[0] = f64::from(scale);
    let solids = packed(&["Solid Font"]);
    call(with_data(create, &solids));

    /* The bundled fallback font is the host's own asset now (Registry::new
     * installs it), so nothing sends it. The engine scans "Fonts/" and hands
     * each file over with its path. */
    let path = CString::new("Fonts/LiberationSans.ttf").unwrap();
    let mut file = blank();
    file.op = op::ADD_FILE;
    call(with_name(with_data(file, BUNDLED), &path));

    solids
}

fn object(size: i32) -> i32 {
    let mut create = blank();
    create.op = op::OBJECT_CREATE;
    create.a = size;
    call(create).value
}

fn state(id: i32) -> Reply {
    let mut request = blank();
    request.op = op::OBJECT_STATE;
    request.a = id;
    call(request)
}

fn set_names(id: i32, names: &[&str]) -> Reply {
    let bytes = packed(names);
    let mut request = blank();
    request.op = op::OBJECT_SET_NAMES;
    request.a = id;
    call(with_data(request, &bytes))
}

fn text_of(reply: &Reply) -> String {
    let bytes: Vec<u8> = reply
        .text
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn list_of(reply: &Reply) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    for _ in 0..reply.count {
        let mut end = at;
        while end < reply.list.len() && reply.list[end] != 0 {
            end += 1;
        }
        let bytes: Vec<u8> = reply.list[at..end].iter().map(|b| *b as u8).collect();
        out.push(String::from_utf8_lossy(&bytes).into_owned());
        at = end + 1;
    }
    out
}

#[test]
fn the_scan_registers_families_and_styles() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    for family in ["Liberation Sans", "liberation sans", "LIBERATION SANS"] {
        let name = CString::new(family).unwrap();
        let mut request = blank();
        request.op = op::PRESENT;
        let reply = call(with_name(request, &name));
        assert!(reply.flags & FLAG_FOUND != 0, "{family} should be present");
    }

    let missing = CString::new("No Such Font").unwrap();
    let mut request = blank();
    request.op = op::PRESENT;
    assert_eq!(call(with_name(request, &missing)).flags & FLAG_FOUND, 0);
}

#[test]
fn a_family_loads_a_face_at_a_size_and_a_substitution_applies() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);

    let family = CString::new("Liberation Sans").unwrap();
    let mut load = blank();
    load.op = op::LOAD;
    load.a = 22;
    let loaded = call(with_name(load, &family));
    assert!(!loaded.handle.is_null(), "no face for the family");

    /* The same request again comes from the pool, not a new face. */
    let mut again = blank();
    again.op = op::LOAD;
    again.a = 22;
    assert_eq!(call(with_name(again, &family)).handle, loaded.handle);

    /* An unknown family falls back to the bundled font. */
    let unknown = CString::new("No Such Font").unwrap();
    let mut fallback = blank();
    fallback.op = op::LOAD;
    fallback.a = 22;
    assert!(
        !call(with_name(fallback, &unknown)).handle.is_null(),
        "no bundled fallback"
    );

    /* The substitution table is consulted before the sets: "Arial\0liberation
     * sans" makes Arial resolve to the file the family has. The target has to
     * be lowercase, because the sets are keyed by lowercased families and the
     * C++ does not lower a substituted value either. */
    let mut substitution = blank();
    substitution.op = op::ADD_SUBSTITUTION;
    let both = packed(&["Arial", "liberation sans"]);
    call(with_data(substitution, &both[..both.len() - 1]));

    let arial = CString::new("Arial").unwrap();
    let mut substituted = blank();
    substituted.op = op::LOAD;
    substituted.a = 22;
    assert_eq!(
        call(with_name(substituted, &arial)).handle,
        loaded.handle,
        "Arial should substitute to Liberation Sans"
    );
}

#[test]
fn a_font_object_keeps_its_attributes_and_resolves_a_face() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);

    let id = object(24);
    assert!(id > 0);
    let start = state(id);
    assert_eq!(start.value, 24);
    assert_eq!(start.values[0], 1.0);
    assert_eq!(start.style, 0);

    let picked = set_names(id, &["No Such Font", "Liberation Sans"]);
    assert!(picked.flags & FLAG_CHANGED != 0);
    assert_eq!(text_of(&picked), "Liberation Sans");
    assert_eq!(list_of(&picked), vec!["No Such Font".to_string()]);

    let mut flag = blank();
    flag.op = op::OBJECT_SET_FLAG;
    flag.a = id;
    flag.b = STYLE_BOLD;
    flag.c = 1;
    call(flag);
    let mut italic = blank();
    italic.op = op::OBJECT_SET_FLAG;
    italic.a = id;
    italic.b = STYLE_ITALIC;
    italic.c = 1;
    call(italic);
    assert_eq!(state(id).style, STYLE_BOLD | STYLE_ITALIC);

    let mut resolve = blank();
    resolve.op = op::OBJECT_RESOLVE;
    resolve.a = id;
    let plain = call(resolve).handle;
    assert!(!plain.is_null());

    /* An outline is a second, separately pooled face. */
    let mut outlined = blank();
    outlined.op = op::OBJECT_RESOLVE;
    outlined.a = id;
    outlined.b = 2;
    let with_outline = call(outlined).handle;
    assert!(!with_outline.is_null());
    assert_ne!(plain, with_outline);

    /* A size change drops the cached faces and reopens at the new size. */
    let mut size = blank();
    size.op = op::OBJECT_SET_SIZE;
    size.a = id;
    size.b = 40;
    assert!(call(size).flags & FLAG_CHANGED != 0);
    assert_eq!(state(id).value, 40);
    let mut resolve = blank();
    resolve.op = op::OBJECT_RESOLVE;
    resolve.a = id;
    assert_ne!(call(resolve).handle, plain);
}

#[test]
fn an_illegal_size_is_refused_only_when_checked() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    let id = object(24);

    let mut request = blank();
    request.op = op::OBJECT_SET_SIZE;
    request.a = id;
    request.b = 5;
    request.c = 1;
    let reply = call(request);
    assert!(reply.flags & FLAG_ILLEGAL != 0);
    assert_eq!(state(id).value, 24, "the size must not have changed");

    let mut unchecked = blank();
    unchecked.op = op::OBJECT_SET_SIZE;
    unchecked.a = id;
    unchecked.b = 5;
    let reply = call(unchecked);
    assert_eq!(reply.flags & FLAG_ILLEGAL, 0);
    assert_eq!(state(id).value, 5);
}

#[test]
fn the_defaults_follow_the_rgss_version_and_can_be_changed() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);

    let mut init = blank();
    init.op = op::DEFAULTS_INIT;
    init.a = 3;
    let reply = call(init);
    assert_eq!(list_of(&reply), vec!["VL Gothic".to_string()]);
    assert_eq!(get_default(DEFAULT_SIZE), 24);
    assert_eq!(get_default(DEFAULT_OUTLINE), 1);
    assert_eq!(get_default(DEFAULT_SHADOW), 0);

    let mut init = blank();
    init.op = op::DEFAULTS_INIT;
    init.a = 2;
    let reply = call(init);
    assert_eq!(
        list_of(&reply),
        vec![
            "UmePlus Gothic".to_string(),
            "MS Gothic".to_string(),
            "Courier New".to_string()
        ]
    );
    assert_eq!(get_default(DEFAULT_SIZE), 20);
    assert_eq!(get_default(DEFAULT_OUTLINE), 0);
    assert_eq!(get_default(DEFAULT_SHADOW), 1);

    let mut init = blank();
    init.op = op::DEFAULTS_INIT;
    init.a = 1;
    let reply = call(init);
    assert_eq!(list_of(&reply), vec!["Arial".to_string()]);
    assert_eq!(get_default(DEFAULT_SIZE), 22);

    /* A new object starts from the defaults. */
    let id = object(0);
    assert_eq!(state(id).value, 22);

    let mut set = blank();
    set.op = op::DEFAULTS_SET;
    set.a = DEFAULT_SIZE;
    set.b = 30;
    call(set);
    assert_eq!(get_default(DEFAULT_SIZE), 30);

    /* A default name is picked through the registry like a font's own. */
    let names = packed(&["No Such Font", "Liberation Sans"]);
    let mut pick = blank();
    pick.op = op::DEFAULTS_SET_NAMES;
    let reply = call(with_data(pick, &names));
    assert!(reply.flags & FLAG_CHANGED != 0);
    assert_eq!(text_of(&reply), "Liberation Sans");
    assert_eq!(list_of(&reply), vec!["No Such Font".to_string()]);
}

fn get_default(field: i32) -> i32 {
    let mut read = blank();
    read.op = op::DEFAULTS_GET;
    read.a = field;
    call(read).value
}

#[test]
fn the_solid_flag_comes_from_the_configured_list() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);

    let id = object(24);
    /* "Solid Font" is in the config's list but has no file, so the pick falls
     * back to the empty name, which never marks a font solid. */
    let reply = set_names(id, &["Solid Font"]);
    assert_eq!(text_of(&reply), "");
    assert_eq!(state(id).style & STYLE_SOLID, 0);

    /* A name that is present and listed is solid; the list is matched exactly,
     * so a differently-cased name is not. */
    let solids = packed(&["Liberation Sans"]);
    let mut create = blank();
    create.op = op::CREATE;
    create.a = 1;
    call(with_data(create, &solids));
    let path = CString::new("Fonts/LiberationSans.ttf").unwrap();
    let mut file = blank();
    file.op = op::ADD_FILE;
    call(with_name(with_data(file, BUNDLED), &path));

    let id = object(24);
    set_names(id, &["Liberation Sans"]);
    assert_ne!(state(id).style & STYLE_SOLID, 0);

    let other = object(24);
    set_names(other, &["liberation sans"]);
    assert_eq!(state(other).style & STYLE_SOLID, 0);
}

#[test]
fn copying_an_object_brings_its_attributes() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);

    let source = object(30);
    set_names(source, &["Liberation Sans"]);
    let mut shadow = blank();
    shadow.op = op::OBJECT_SET_FLAG;
    shadow.a = source;
    shadow.b = STYLE_SHADOW;
    shadow.c = 1;
    call(shadow);

    let destination = object(12);
    let mut copy = blank();
    copy.op = op::OBJECT_COPY;
    copy.a = destination;
    copy.b = source;
    call(copy);

    let copied = state(destination);
    assert_eq!(copied.value, 30);
    assert_eq!(copied.style & STYLE_SHADOW, STYLE_SHADOW);

    /* The copy resolves the same name and size, so the face comes from the
     * pool the original filled. */
    let mut resolve = blank();
    resolve.op = op::OBJECT_RESOLVE;
    resolve.a = source;
    let original = call(resolve).handle;
    let mut resolve = blank();
    resolve.op = op::OBJECT_RESOLVE;
    resolve.a = destination;
    assert_eq!(call(resolve).handle, original);

    /* Freeing the destination leaves the source usable. */
    let mut free = blank();
    free.op = op::OBJECT_FREE;
    free.a = destination;
    call(free);
    let mut resolve = blank();
    resolve.op = op::OBJECT_RESOLVE;
    resolve.a = source;
    assert!(!call(resolve).handle.is_null());
}

#[test]
fn a_missing_object_is_an_error_not_a_panic() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    let mut request = blank();
    request.op = op::OBJECT_STATE;
    request.a = 4242;
    let mut reply = Reply::default();
    // SAFETY: the packets are valid for the call.
    let status = unsafe { (HOST_FONTS.run)(no_user(), &request, &mut reply) };
    assert_ne!(status, 0);
    assert!(error().contains("Font object"));
}

#[test]
fn null_packets_fail_without_unwinding() {
    let _turn = take_turn();
    let mut reply = Reply::default();
    // SAFETY: null is the documented "no request" input.
    let status = unsafe { (HOST_FONTS.run)(no_user(), ptr::null(), &mut reply) };
    assert_ne!(status, 0);
    // SAFETY: null is the documented "no request" input.
    let status = unsafe { (HOST_FONTS.run)(no_user(), &blank(), ptr::null_mut()) };
    assert_ne!(status, 0);
    // SAFETY: the pointer lives on this thread.
    assert!(!unsafe { (HOST_FONTS.error)(no_user()) }.is_null());
}

#[test]
fn an_unknown_op_is_refused() {
    let _turn = take_turn();
    let mut request = blank();
    request.op = 999;
    let mut reply = Reply::default();
    // SAFETY: the packets are valid for the call.
    let status = unsafe { (HOST_FONTS.run)(no_user(), &request, &mut reply) };
    assert_ne!(status, 0);
    assert!(error().contains("unknown font op"));
}

#[test]
fn the_packet_strings_are_the_ones_the_engine_reads() {
    let _turn = take_turn();
    assert_eq!(TEXT, 256);
    assert_eq!(font_host::LIST, 512);
    let _: [c_char; TEXT] = [0; TEXT];
    let _: c_int = FLAG_FOUND;
}

/// The Ruby flags set only their own style bit, and clearing one leaves the
/// others as they were.
#[test]
fn the_ruby_flags_set_only_their_own_style_bit() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    let id = object(22);
    for (which, bit) in [
        (Flag::Bold, STYLE_BOLD),
        (Flag::Italic, STYLE_ITALIC),
        (Flag::Shadow, STYLE_SHADOW),
        (Flag::Outline, STYLE_OUTLINE),
    ] {
        let before = state(id).style;
        assert_eq!(RUBY_FONTS.flag(id, which), Ok(before & bit != 0));

        RUBY_FONTS.set_flag(id, which, true).unwrap();
        assert_eq!(state(id).style, before | bit, "{which:?} on");
        assert_eq!(RUBY_FONTS.flag(id, which), Ok(true));

        RUBY_FONTS.set_flag(id, which, false).unwrap();
        assert_eq!(state(id).style, before & !bit, "{which:?} off");
        assert_eq!(RUBY_FONTS.flag(id, which), Ok(false));
    }
}

/// The class defaults are the defaults fields, read and written as the
/// registry keeps them; each is restored after the check.
#[test]
fn the_ruby_defaults_are_the_default_fields() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);

    for (which, field) in [
        (Flag::Bold, DEFAULT_BOLD),
        (Flag::Italic, DEFAULT_ITALIC),
        (Flag::Shadow, DEFAULT_SHADOW),
        (Flag::Outline, DEFAULT_OUTLINE),
    ] {
        let saved = get_default(field) != 0;

        RUBY_FONTS.set_default_flag(which, true).unwrap();
        assert_eq!(get_default(field), 1, "{which:?} field on");
        assert_eq!(RUBY_FONTS.default_flag(which), Ok(true));

        RUBY_FONTS.set_default_flag(which, false).unwrap();
        assert_eq!(get_default(field), 0, "{which:?} field off");

        RUBY_FONTS.set_default_flag(which, saved).unwrap();
    }

    let saved = get_default(DEFAULT_SIZE);
    RUBY_FONTS.set_default_size(31).unwrap();
    assert_eq!(get_default(DEFAULT_SIZE), 31);
    assert_eq!(RUBY_FONTS.default_size(), Ok(31));
    RUBY_FONTS.set_default_size(saved).unwrap();
}

/// A size outside the host's range is `Illegal` and leaves the size alone;
/// the Ruby setter always checks.
#[test]
fn the_ruby_size_refuses_an_illegal_range_and_keeps_the_size() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    let id = object(22);
    assert_eq!(RUBY_FONTS.set_size(id, 5), Err(FontFailure::Illegal));
    assert_eq!(RUBY_FONTS.set_size(id, 97), Err(FontFailure::Illegal));
    assert_eq!(RUBY_FONTS.size(id), Ok(22));

    RUBY_FONTS.set_size(id, 30).unwrap();
    assert_eq!(RUBY_FONTS.size(id), Ok(30));
}

/// An object the registry does not have is a host failure, not a panic.
#[test]
fn the_ruby_methods_fail_as_host_errors_for_a_missing_object() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    assert!(matches!(RUBY_FONTS.size(9999), Err(FontFailure::Host(_))));
    assert!(matches!(
        RUBY_FONTS.flag(9999, Flag::Bold),
        Err(FontFailure::Host(_))
    ));
    assert!(matches!(
        RUBY_FONTS.set_size(9999, 22),
        Err(FontFailure::Host(_))
    ));
}

/// `Font.exist?` finds a family the scan registered, in any case, and reads a
/// name that is not UTF-8 as no family, as the host always did.
#[test]
fn the_ruby_exist_reads_utf8_families_only() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    assert_eq!(RUBY_FONTS.does_exist(b"Liberation Sans"), Ok(true));
    assert_eq!(RUBY_FONTS.does_exist(b"LIBERATION sans"), Ok(true));
    assert_eq!(RUBY_FONTS.does_exist(b"No Such Font"), Ok(false));
    assert_eq!(
        RUBY_FONTS.does_exist(b"\xff\xfe"),
        RUBY_FONTS.does_exist(b""),
        "a name that is not UTF-8 is the empty name"
    );
}

/// Names with no file are accepted: the registry reports them and keeps
/// going, so the call succeeds.
#[test]
fn the_ruby_names_are_set_and_missing_ones_do_not_fail() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    let id = object(22);
    assert_eq!(RUBY_FONTS.set_name(id, &[b"No Such Font".to_vec()]), Ok(()));
    assert_eq!(
        RUBY_FONTS.set_name(id, &[b"Liberation Sans".to_vec()]),
        Ok(())
    );
    assert_eq!(RUBY_FONTS.set_default_name(&[]), Ok(()));
}

/// The channels a host Color holds, as `Color#red` and the others read them.
fn channels(color: susanoo_ruby::values::Handle) -> [f64; 4] {
    // SAFETY: a live host Color (the registry made it, or Ruby's Color object
    // owns it); this only reads its values.
    unsafe { (*(color.raw() as *const crate::etc_host::Color)).channels() }
}

/// A host Color of the test's own, in a handle the registry can copy from.
fn test_color(values: [f64; 4]) -> susanoo_ruby::values::Handle {
    let pointer = Box::into_raw(Box::new(crate::etc_host::Color::new(values)));
    // SAFETY: a box the test made, non-null and alive until `release_color`.
    unsafe {
        susanoo_ruby::values::Handle::from_raw(susanoo_ruby::engine::Kind::Color, pointer.cast())
    }
    .expect("a box is not null")
}

/// Releases a colour the test made (the Ruby Color object does this for the
/// ones the registry hands it).
fn release_color(color: susanoo_ruby::values::Handle) {
    // SAFETY: an owned box from `test_color` or a clone the registry made for
    // a Ruby Color object, released once.
    drop(unsafe { Box::from_raw(color.raw() as *mut crate::etc_host::Color) });
}

/// The Font objects and their colours: what `FontPrivate` owned in C++.
///
/// The object owns its two `Tmp` colours (clones of the class defaults, freed
/// with it), and the pair Ruby reads as `#color`/`#out_color` is a clone made by
/// `init_dyn_attribs` that the Ruby `Color` object owns — hence the copies and
/// the distinct addresses checked here. The test releases the Ruby-owned ones
/// itself, as the Ruby typed data would.
#[test]
fn a_font_object_owns_its_colours_and_the_class_owns_the_defaults() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);

    /* `makeDefaults`: white, and black at half alpha. RGSS3, so that both class
     * colours are clones `initDefaultDynAttribs` made (an RGSS1 class keeps the
     * out colour as its `Tmp` object and wraps no `default_out_color`). The
     * `Tmp` pair is the host's, for the process, so the test never frees it. */
    RUBY_FONTS.init_default_dyn_attribs(3);
    let class_color = RUBY_FONTS.default_color(false).expect("the class colour");
    let class_out = RUBY_FONTS
        .default_color(true)
        .expect("the class out colour");
    assert_eq!(channels(class_color), [255.0, 255.0, 255.0, 255.0]);
    assert_eq!(channels(class_out), [0.0, 0.0, 0.0, 128.0]);

    /* A new object copies them: the same values, its own objects. */
    let id = RUBY_FONTS.create_object(22).expect("an object");
    let own = RUBY_FONTS.color(id, false).expect("the object colour");
    let own_out = RUBY_FONTS.color(id, true).expect("the object out colour");
    assert_eq!(channels(own), [255.0, 255.0, 255.0, 255.0]);
    assert_eq!(channels(own_out), [0.0, 0.0, 0.0, 128.0]);
    // SAFETY: live handles; the addresses are only compared.
    assert_ne!(unsafe { own.raw() }, unsafe { class_color.raw() });
    // SAFETY: as above.
    assert_ne!(unsafe { own_out.raw() }, unsafe { class_out.raw() });

    /* `initDynAttribs` (RGSS1): #color becomes a clone of the object's own
     * colour (which the Ruby Color object then owns), #out_color stays the
     * object's own. */
    RUBY_FONTS.init_dyn_attribs(id, 1);
    let wrapped = RUBY_FONTS.color(id, false).expect("the wrapped colour");
    assert_eq!(channels(wrapped), [255.0, 255.0, 255.0, 255.0]);
    // SAFETY: live handles.
    assert_ne!(unsafe { wrapped.raw() }, unsafe { own.raw() });
    // SAFETY: live handles.
    assert_eq!(
        unsafe { RUBY_FONTS.color(id, true).expect("the out colour").raw() },
        unsafe { own_out.raw() }
    );

    /* `Font#color=` copies values into the object's colour, so the Color object
     * a game holds stays that object. */
    let red = test_color([255.0, 0.0, 0.0, 255.0]);
    RUBY_FONTS.set_color(id, false, red);
    assert_eq!(channels(wrapped), [255.0, 0.0, 0.0, 255.0]);
    // SAFETY: live handles.
    assert_eq!(
        unsafe { RUBY_FONTS.color(id, false).expect("the colour").raw() },
        unsafe { wrapped.raw() }
    );

    /* `Font.default_color=` copies into the class colour in place, and an
     * object made afterwards starts from it (the C++ statics did the same). */
    RUBY_FONTS.set_default_color(false, red);
    assert_eq!(channels(class_color), [255.0, 0.0, 0.0, 255.0]);
    let later = RUBY_FONTS.create_object(22).expect("a later object");
    let later_color = RUBY_FONTS.color(later, false).expect("its colour");
    assert_eq!(channels(later_color), [255.0, 0.0, 0.0, 255.0]);

    /* A copy takes copies of the colours the other object holds. */
    let copy = RUBY_FONTS.clone_object(id).expect("a copy");
    let copied = RUBY_FONTS.color(copy, false).expect("the copy colour");
    assert_eq!(channels(copied), [255.0, 0.0, 0.0, 255.0]);
    // SAFETY: live handles.
    assert_ne!(unsafe { copied.raw() }, unsafe { wrapped.raw() });
    /* `copied` is the copy's own colour (the clone `init_dyn_attribs` would
     * wrap comes later), so `destroy_object` releases it; the test does not. */

    /* Assignment copies the values into the destination's own colours. */
    let green = test_color([0.0, 255.0, 0.0, 255.0]);
    RUBY_FONTS.set_color(copy, false, green);
    RUBY_FONTS.assign_object(later, copy);
    let assigned = RUBY_FONTS.color(later, false).expect("the assigned colour");
    assert_eq!(channels(assigned), [0.0, 255.0, 0.0, 255.0]);
    // SAFETY: live handles.
    assert_eq!(unsafe { assigned.raw() }, unsafe { later_color.raw() });

    /* `initDynAttribs` from RGSS3 replaces #out_color too. */
    let blue = test_color([0.0, 0.0, 255.0, 64.0]);
    RUBY_FONTS.set_color(copy, true, blue);
    RUBY_FONTS.init_dyn_attribs(copy, 3);
    let out = RUBY_FONTS
        .color(copy, true)
        .expect("the wrapped out colour");
    assert_eq!(channels(out), [0.0, 0.0, 255.0, 64.0]);
    let copy_color = RUBY_FONTS.color(copy, false).expect("the wrapped colour");
    assert_eq!(channels(copy_color), [0.0, 255.0, 0.0, 255.0]);

    /* A new binding run resets the class colours from the process-lifetime
     * `Tmp` pair, not from what a game set: `initDefaultDynAttribs` clones the
     * `Tmp` colours, as the C++ always did (a Reset showed white again). */
    let _solids = registry(1.0, true);
    RUBY_FONTS.init_default_dyn_attribs(3);
    let after_reset = RUBY_FONTS.default_color(false).expect("the class colour");
    assert_eq!(channels(after_reset), [255.0, 255.0, 255.0, 255.0]);
    let after_reset_out = RUBY_FONTS
        .default_color(true)
        .expect("the class out colour");
    assert_eq!(channels(after_reset_out), [0.0, 0.0, 0.0, 128.0]);

    /* Releasing the objects frees the pair each owns; the clones Ruby would own
     * are the test's to release here. */
    RUBY_FONTS.destroy_object(id);
    RUBY_FONTS.destroy_object(later);
    RUBY_FONTS.destroy_object(copy);
    release_color(wrapped);
    release_color(class_color);
    release_color(class_out);
    release_color(out);
    release_color(copy_color);
    release_color(red);
    release_color(green);
    release_color(blue);
    /* `after_reset` and `after_reset_out` are the class colours in use: the
     * host's, and white/black again after the second binding run. */
    let _ = (after_reset, after_reset_out);
}

/// The bundled fallback is the file this build chose: Liberation Sans by
/// default, WenQuanYi Micro Hei with `cjk-fallback-font`. Both variants run
/// the same check, once per feature setting (`cargo nextest` with and without
/// `--features cjk-fallback-font`).
#[test]
fn the_bundled_fallback_is_the_variant_the_build_chose() {
    let _turn = take_turn();
    let _solids = registry(1.0, true);
    let (file, family): (&str, &[u8]) = if cfg!(feature = "cjk-fallback-font") {
        ("wqymicrohei.ttf", b"WenQuanYi Micro Hei")
    } else {
        ("liberation.ttf", b"Liberation Sans")
    };

    let path = format!("{}/../../runtime/fonts/{file}", env!("CARGO_MANIFEST_DIR"));
    let on_disk = std::fs::read(&path).expect("the bundled font is in the source tree");
    assert!(
        font_host::BUNDLED_FONT == on_disk.as_slice(),
        "{file} is not the bundled font"
    );

    let (fam, _) = susanoo_font::family_style(font_host::BUNDLED_FONT).expect("a named font");
    assert_eq!(fam, family);

    /* The table opens the same face the registry falls back to. */
    let mut request = blank();
    request.op = op::BUNDLED;
    request.a = 22;
    assert!(!call(request).handle.is_null(), "no bundled face");
}
