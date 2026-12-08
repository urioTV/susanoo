//! `Window` in RGSS2 and 3: the methods of
//! `runtime/mkxp-z/binding/windowvx-binding.cpp`, over the same host record
//! RGSS1's window uses ([`crate::window`]).
//!
//! The object is the host's (`crates/susanoo-scene/src/window_vx.rs`), and so
//! is what it points at: the windowskin, the contents, the cursor rectangle,
//! the tone (RGSS3) and the offscreen target its base always goes through.
//! What is left in C++ is nothing: the class, its typed data, its allocator and
//! every method are this module's, as the RGSS1 window's are `crate::window`'s.
//! From RGSS3 the constructor takes x, y, width and height and ignores any
//! other count, as the C++ did: only exactly four arguments are read, and the
//! rest are zero. RGSS2's takes an optional viewport.
//!
//! The two classes share a typed-data *shape* but not a type: `disposed
//! window` is the message both produce, and `rb_typeddata_is_kind_of` compares
//! the type pointer, so RGSS1's `Window` and RGSS3's are still distinct (a
//! game never sees both at once, but a VM defined for one must not accept the
//! other's object).

use std::ffi::c_void;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, RClass, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding;
use crate::engine::Kind as ValueKind;
use crate::scene::{self, prop};
use crate::typed;
use crate::window::{
    bitmap_set, dispose_record, int_property, object_get, objects, own_value, record_disposed,
    record_of, reference, value_set,
};

/// Runs `body` with a panic guard: a free function runs from the GC and an
/// allocator from `rb_obj_alloc`, and neither may see a Rust panic cross a C
/// frame.
fn guarded<T>(what: &str, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("susanoo: the {what} of a Window panicked");
            std::process::abort()
        }
    }
}

/// Releases a `Window`'s record (`RUBY_DATA_FUNC`): disposal first, as
/// `~WindowVX` called `dispose()`.
///
/// # Safety
/// `data` is a handle [`WindowObjects::create`] made, released exactly once.
unsafe extern "C" fn free_window_vx(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    guarded("free function", || {
        if let Some(windows) = crate::window::try_objects() {
            if !windows.disposed(data) && !scene::dispose_hosted_raw(data) {
                eprintln!("susanoo: a Window's disposal failed while it was collected");
                std::process::abort();
            }
            windows.destroy(data);
        }
    });
}

/// The typed data of RGSS2/3's `Window`: its own type, named `Window` as the
/// C++ `DEF_TYPE_CUSTOMNAME(WindowVX, "Window")` named it.
static WINDOW_VX_TYPE: typed::DataType = typed::DataType::new(b"Window\0", free_window_vx);

/// The `rb_data_type_t` the class is made with (the allocator and `adopt`).
pub fn data_type() -> *const rb_sys::rb_data_type_t {
    WINDOW_VX_TYPE.as_ptr()
}

/// `Window.allocate`: a typed-data object that holds no window yet.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `Window` class.
unsafe extern "C" fn allocate_window_vx(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together; the object holds no
        // window yet, which the type's free function accepts (NULL).
        unsafe {
            rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), WINDOW_VX_TYPE.as_ptr())
        }
    })
}

/// `Window#initialize`: RGSS3 takes x, y, width and height (only exactly four
/// are read); RGSS2 takes an optional viewport. The cursor rectangle — and, in
/// RGSS3, the tone — the window owns are the objects a script reads.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_frozen(this)?;
    let windows = objects(ruby)?;
    let version = scene::rgss_version();
    let (scene_record, join_child, box_) = if version >= 3 {
        // `new Window(x, y, width, height)`: the four are read only when
        // exactly four were given; otherwise they stay zero and no argument is
        // refused.
        let box_ = if argv.len() == 4 {
            let args = binding::scan(ruby, argv, "iiii")?;
            [args.int(0), args.int(1), args.int(2), args.int(3)]
        } else {
            [0, 0, 0, 0]
        };
        // RGSS3's constructor registers in the screen's scene, viewport or not.
        (scene::screen_scene(), false, Some(box_))
    } else {
        let (viewport, viewport_object) = scene::viewport_argument(ruby, argv)?;
        let scene_record = if viewport_object.is_null() {
            scene::screen_scene()
        } else {
            scene::viewport_scene(viewport_object)
        };
        // RGSS2/3 join no RGSS1 child list (`ViewportElement::joinViewport`
        // returned early for them).
        scene::ivar_set(this, "viewport", viewport)?;
        (scene_record, false, None)
    };
    let window = windows.create(scene::Kind::WindowVx, scene_record, join_child, box_);
    if window.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host made no Window",
        ));
    }
    // SAFETY: the receiver is a `Window`'s typed-data object; the record's
    // ownership passes to it.
    unsafe { typed::adopt_type(this.as_raw(), WINDOW_VX_TYPE.as_ptr(), window) };
    own_value(
        ruby,
        this,
        window,
        "cursor_rect",
        ValueKind::Rect,
        reference::CURSOR_RECT,
    )?;
    if version >= 3 {
        own_value(ruby, this, window, "tone", ValueKind::Tone, reference::TONE)?;
    }

    // A fresh 1x1 bitmap, made the way `Bitmap.new(1, 1)` makes one so it has
    // the same property objects (`bitmapInitProps`); the C++ called the
    // Bitmap binding's own helper here. The window does not draw it: it is the
    // `contents` a script replaces through `contents=`.
    let contents = new_bitmap(ruby, 1, 1)?;
    scene::ivar_set(this, "contents", contents)?;
    Ok(this)
}

/// A Bitmap of the given size, through the Bitmap class's own `initialize`.
fn new_bitmap(ruby: &Ruby, width: i32, height: i32) -> Result<Value, Error> {
    // Through `new`, with magnus building the arguments: a VALUE is not a C
    // integer (a Fixnum is `(n << 1) | 1`), so an integer written here by hand
    // arrives as a different number.
    let klass: RClass = ruby.class_object().const_get("Bitmap")?;
    klass.funcall("new", (width, height))
}

fn dispose(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    dispose_record(ruby, this, WINDOW_VX_TYPE.as_ptr())
}

fn disposed(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    record_disposed(ruby, this, WINDOW_VX_TYPE.as_ptr())
}

fn update(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    objects(ruby)?.update(window);
    Ok(ruby.qnil().as_value())
}

fn move_window(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    let args = binding::scan(ruby, argv, "iiii")?;
    let (x, y, width, height) = (args.int(0), args.int(1), args.int(2), args.int(3));
    objects(ruby)?.move_window(window, x, y, width, height);
    Ok(ruby.qnil().as_value())
}

fn open(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    Ok(objects(ruby)?.open(window))
}

fn closed(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    Ok(objects(ruby)?.closed(window))
}

fn z(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    Ok(objects(ruby)?.get(window, prop::Z) as i64)
}

fn z_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    let args = binding::scan(ruby, argv, "i")?;
    let value = args.int(0);
    objects(ruby)?.set(window, prop::Z, f64::from(value));
    Ok(ruby.integer_from_i64(i64::from(value)).as_value())
}

fn visible(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    Ok(objects(ruby)?.get(window, prop::VISIBLE) != 0.0)
}

fn visible_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    let args = binding::scan(ruby, argv, "b")?;
    let on = binding::bool_arg_of(&args, 0);
    objects(ruby)?.set(window, prop::VISIBLE, f64::from(u8::from(on)));
    Ok(if on {
        ruby.qtrue().as_value()
    } else {
        ruby.qfalse().as_value()
    })
}

fn viewport(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    scene::ivar_get(this, "viewport")
}

fn viewport_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    let args = binding::scan(ruby, argv, "o")?;
    let argument = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
    let viewport = if argument.is_nil() {
        std::ptr::null_mut()
    } else {
        scene::checked(ruby, argument, scene::Kind::Viewport)?
    };
    scene::check_frozen(this)?;
    let scene_record = if viewport.is_null() {
        scene::screen_scene()
    } else {
        scene::viewport_scene(viewport)
    };
    let join_child = !viewport.is_null() && scene::rgss_version() == 1;
    objects(ruby)?.set_viewport(window, scene_record, join_child);
    scene::ivar_set(this, "viewport", argument)?;
    Ok(argument)
}

fn windowskin(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    object_get(this, "windowskin")
}

fn windowskin_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    bitmap_set(
        ruby,
        this,
        argv,
        WINDOW_VX_TYPE.as_ptr(),
        reference::WINDOWSKIN,
        "windowskin",
    )
}

fn contents(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    object_get(this, "contents")
}

fn contents_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    bitmap_set(
        ruby,
        this,
        argv,
        WINDOW_VX_TYPE.as_ptr(),
        reference::CONTENTS,
        "contents",
    )
}

fn cursor_rect(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    scene::ivar_get(this, "cursor_rect")
}

fn cursor_rect_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    value_set(
        ruby,
        this,
        argv,
        WINDOW_VX_TYPE.as_ptr(),
        ValueKind::Rect,
        reference::CURSOR_RECT,
    )
}

fn tone(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    record_of(ruby, this, WINDOW_VX_TYPE.as_ptr())?;
    scene::ivar_get(this, "tone")
}

fn tone_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    value_set(
        ruby,
        this,
        argv,
        WINDOW_VX_TYPE.as_ptr(),
        ValueKind::Tone,
        reference::TONE,
    )
}

int_property!(x, x_set, prop::X, WINDOW_VX_TYPE);
int_property!(y, y_set, prop::Y, WINDOW_VX_TYPE);
int_property!(width, width_set, prop::WIDTH, WINDOW_VX_TYPE);
int_property!(height, height_set, prop::HEIGHT, WINDOW_VX_TYPE);
int_property!(ox, ox_set, prop::OX, WINDOW_VX_TYPE);
int_property!(oy, oy_set, prop::OY, WINDOW_VX_TYPE);
int_property!(padding, padding_set, prop::PADDING, WINDOW_VX_TYPE);
int_property!(
    padding_bottom,
    padding_bottom_set,
    prop::PADDING_BOTTOM,
    WINDOW_VX_TYPE
);
int_property!(opacity, opacity_set, prop::OPACITY, WINDOW_VX_TYPE);
int_property!(
    back_opacity,
    back_opacity_set,
    prop::BACK_OPACITY,
    WINDOW_VX_TYPE
);
int_property!(
    contents_opacity,
    contents_opacity_set,
    prop::CONTENTS_OPACITY,
    WINDOW_VX_TYPE
);
int_property!(openness, openness_set, prop::OPENNESS, WINDOW_VX_TYPE);

crate::window::bool_property!(active, active_set, prop::ACTIVE, WINDOW_VX_TYPE);
crate::window::bool_property!(pause, pause_set, prop::PAUSE, WINDOW_VX_TYPE);
crate::window::bool_property!(
    arrows_visible,
    arrows_visible_set,
    prop::ARROWS_VISIBLE,
    WINDOW_VX_TYPE
);

/// Defines the class, its typed data and its allocator: what
/// `windowVXBindingInit` did in C++.
pub fn define_class(ruby: &Ruby) -> Result<(), Error> {
    let klass: RClass = ruby.define_class("Window", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a Window
    // that holds no window yet.
    unsafe { rb_sys::rb_define_alloc_func(klass.as_raw(), Some(allocate_window_vx)) };
    Ok(())
}

/// Defines `Window` and its methods, in the order `windowVXBindingInit` and the
/// binding defined them. The class is the RGSS3 one; RGSS2 only lacks `move`,
/// `open?`, `close?`, `arrows_visible`, `padding`, `padding_bottom` and `tone`.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    define_class(ruby)?;
    let klass: RClass = ruby.class_object().const_get("Window")?;

    klass.define_method("dispose", method!(dispose, -1))?;
    klass.define_method("disposed?", method!(disposed, -1))?;
    klass.define_method("update", method!(update, -1))?;
    klass.define_method("z", method!(z, -1))?;
    klass.define_method("z=", method!(z_set, -1))?;
    klass.define_method("visible", method!(visible, -1))?;
    klass.define_method("visible=", method!(visible_set, -1))?;
    klass.define_method("viewport", method!(viewport, -1))?;
    klass.define_method("viewport=", method!(viewport_set, -1))?;
    klass.define_method("initialize", method!(initialize, -1))?;

    klass.define_method("windowskin", method!(windowskin, -1))?;
    klass.define_method("windowskin=", method!(windowskin_set, -1))?;
    klass.define_method("contents", method!(contents, -1))?;
    klass.define_method("contents=", method!(contents_set, -1))?;
    klass.define_method("cursor_rect", method!(cursor_rect, -1))?;
    klass.define_method("cursor_rect=", method!(cursor_rect_set, -1))?;
    klass.define_method("active", method!(active, -1))?;
    klass.define_method("active=", method!(active_set, -1))?;
    klass.define_method("pause", method!(pause, -1))?;
    klass.define_method("pause=", method!(pause_set, -1))?;
    klass.define_method("x", method!(x, -1))?;
    klass.define_method("x=", method!(x_set, -1))?;
    klass.define_method("y", method!(y, -1))?;
    klass.define_method("y=", method!(y_set, -1))?;
    klass.define_method("width", method!(width, -1))?;
    klass.define_method("width=", method!(width_set, -1))?;
    klass.define_method("height", method!(height, -1))?;
    klass.define_method("height=", method!(height_set, -1))?;
    klass.define_method("ox", method!(ox, -1))?;
    klass.define_method("ox=", method!(ox_set, -1))?;
    klass.define_method("oy", method!(oy, -1))?;
    klass.define_method("oy=", method!(oy_set, -1))?;
    klass.define_method("opacity", method!(opacity, -1))?;
    klass.define_method("opacity=", method!(opacity_set, -1))?;
    klass.define_method("back_opacity", method!(back_opacity, -1))?;
    klass.define_method("back_opacity=", method!(back_opacity_set, -1))?;
    klass.define_method("contents_opacity", method!(contents_opacity, -1))?;
    klass.define_method("contents_opacity=", method!(contents_opacity_set, -1))?;
    klass.define_method("openness", method!(openness, -1))?;
    klass.define_method("openness=", method!(openness_set, -1))?;

    if scene::rgss_version() >= 3 {
        klass.define_method("move", method!(move_window, -1))?;
        klass.define_method("open?", method!(open, -1))?;
        klass.define_method("close?", method!(closed, -1))?;

        klass.define_method("arrows_visible", method!(arrows_visible, -1))?;
        klass.define_method("arrows_visible=", method!(arrows_visible_set, -1))?;
        klass.define_method("padding", method!(padding, -1))?;
        klass.define_method("padding=", method!(padding_set, -1))?;
        klass.define_method("padding_bottom", method!(padding_bottom, -1))?;
        klass.define_method("padding_bottom=", method!(padding_bottom_set, -1))?;
        klass.define_method("tone", method!(tone, -1))?;
        klass.define_method("tone=", method!(tone_set, -1))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two windows are two typed data types with the same display name: the
    /// class a VM defines is one of them, and a value of the other is refused.
    #[test]
    fn the_vx_type_is_not_the_rgss1_one() {
        assert_ne!(data_type(), crate::window::data_type());
        // SAFETY: both are statics this test owns; Ruby only reads them.
        let data = unsafe { &*data_type() };
        // SAFETY: `wrap_struct_name` is the NUL-terminated literal above.
        let name = unsafe { std::ffi::CStr::from_ptr(data.wrap_struct_name) };
        assert_eq!(name.to_str().unwrap(), "Window");
        assert!(data.function.dfree.is_some());
        assert!(data.function.dmark.is_none());
    }

    /// The RGSS2/3 attributes the class adds are the binding's numbers.
    #[test]
    fn the_vx_attributes_are_the_bindings_numbers() {
        assert_eq!(prop::PADDING, 48);
        assert_eq!(prop::PADDING_BOTTOM, 49);
        assert_eq!(prop::OPENNESS, 50);
        assert_eq!(prop::ARROWS_VISIBLE, 51);
        // The host object's own enum (`MkxpzWindowVXProp`) numbers them
        // differently, which is why the host translates them by name; the host
        // crate pins that side (`scene_host_tests.rs`).
        assert_eq!(reference::CURSOR_RECT, 8);
        assert_eq!(reference::TONE, 4);
    }
}
