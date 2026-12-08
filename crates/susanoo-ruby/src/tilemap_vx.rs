//! `Tilemap` in RGSS2 and 3, with its `BitmapArray`: the class, its typed data
//! and its methods — the seventh scene element whose object is Rust's.
//!
//! A Ruby `Tilemap` holds the host's record in its typed data: the scene
//! object (`susanoo_scene::tilemap_vx`: the atlas with the shadow set, the tile
//! shapes of the nine autotile images, both layers, the animation and the
//! flashing tiles), the *elements* that put it in a scene — the ground at z 0
//! and the tiles drawn over the player at z 200, as the C++ `TilemapVXPrivate`
//! and its `AboveLayer` were — the disposable record `Graphics.reset` and a
//! viewport's RGSS1 cascade reach, and the nine images and three tables it
//! points at. The prepare is the host's (`MkxpzHostScene::prepareHosted`), as
//! for RGSS1's tilemap.
//!
//! The calls are [`crate::tilemap`]'s trait (`TilemapObjects`): the two
//! tilemaps are one host record, so one implementation serves both and `kind`
//! says which the object is.
//!
//! Behaviour kept from the C++ facade and the binding: `initialize` takes an
//! optional viewport, registers every layer in its scene, joins the viewport's
//! RGSS1 child list (RGSS2/3 joins none, as `ViewportElement::joinViewport`
//! returned early there) and makes the `bitmaps` view with its own `array` of
//! the nine images; the flags table is `flags` from RGSS3 and `passages`
//! before it; `bitmaps[i] = bitmap` goes through the shared bitmap rule;
//! `viewport=` moves both layers; every accessor checks disposal first.

use magnus::rb_sys::AsRawValue;
use magnus::{Error, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding;
use crate::engine::Kind as ValueKind;
use crate::scene::{self, Expected, Kind, prop};
use crate::tilemap::{
    self, TilemapObjects, VX_BITMAPS, bool_property, int_property, object_property, reference,
};
use crate::typed;

/// The typed data of RGSS2/3's `Tilemap`. Not one of the four value classes, so
/// it is not `crate::typed::data_type`'s, and not RGSS1's either: the free
/// function is the tilemap module's, and the two classes never exist in one VM.
static TILEMAP_VX_TYPE: typed::DataType = typed::DataType::new(b"Tilemap\0", tilemap::free_tilemap);

/// The typed data of `Tilemap::BitmapArray`: a window on the tilemap's slots.
static BITMAP_ARRAY_TYPE: typed::DataType =
    typed::DataType::new(b"BitmapArray\0", tilemap::free_view);

/// `Tilemap.allocate`: a typed-data object that holds no tilemap yet.
///
/// # Safety
/// Called by Ruby's allocator protocol with the RGSS2/3 `Tilemap` class.
unsafe extern "C" fn allocate_tilemap(klass: VALUE) -> VALUE {
    unsafe { tilemap::allocate_with(klass, TILEMAP_VX_TYPE.as_ptr()) }
}

/// The class's typed data, for the attributes the class defines.
fn data_type() -> *const rb_sys::rb_data_type_t {
    TILEMAP_VX_TYPE.as_ptr()
}

/// `Tilemap::BitmapArray.allocate`: the same, with no tilemap behind it.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `BitmapArray` class.
unsafe extern "C" fn allocate_bitmap_array(klass: VALUE) -> VALUE {
    unsafe { tilemap::allocate_with(klass, BITMAP_ARRAY_TYPE.as_ptr()) }
}

fn objects(ruby: &Ruby) -> Result<&'static dyn TilemapObjects, Error> {
    tilemap::objects(ruby)
}

/// `Tilemap#initialize`: the optional viewport (`|o`), the record with its two
/// layers in the viewport's scene (or the screen's) and the `bitmaps` view.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_frozen(this)?;
    let tilemaps = objects(ruby)?;
    let (viewport, viewport_object) = scene::viewport_argument(ruby, argv)?;
    let scene_record = if viewport_object.is_null() {
        scene::screen_scene()
    } else {
        scene::viewport_scene(viewport_object)
    };
    let join_child = !viewport_object.is_null() && scene::rgss_version() == 1;
    let tilemap = tilemaps.create(Kind::TilemapVx, scene_record, join_child);
    if tilemap.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host made no Tilemap",
        ));
    }
    // SAFETY: the receiver is a `Tilemap`'s typed-data object; the record's
    // ownership passes to it (and the one it held is released).
    unsafe { typed::adopt_type(this.as_raw(), TILEMAP_VX_TYPE.as_ptr(), tilemap) };
    scene::ivar_set(this, "viewport", viewport)?;

    // Reinitialising: the old view points into the element being replaced.
    tilemap::clear_view(this, "bitmap_array", BITMAP_ARRAY_TYPE.as_ptr());

    let tilemap_class = scene::top_class(ruby, "Tilemap")?;
    let array_class: magnus::RClass = tilemap_class.const_get("BitmapArray")?;
    let view = tilemap::wrap_view(
        ruby,
        this,
        array_class,
        BITMAP_ARRAY_TYPE.as_ptr(),
        "bitmap_array",
        tilemap,
    )?;
    let array = ruby.ary_new_capa(VX_BITMAPS as usize);
    for _ in 0..VX_BITMAPS {
        array.push(ruby.qnil())?;
    }
    scene::ivar_set(view, "array", array.as_value())?;
    scene::ivar_set(view, "tilemap", this)?;
    Ok(this)
}

fn dispose(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    tilemap::dispose_record(ruby, this, TILEMAP_VX_TYPE.as_ptr())
}

fn disposed(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    tilemap::is_disposed(ruby, this, TILEMAP_VX_TYPE.as_ptr())
}

/// `bitmaps`: the `bitmap_array` instance variable, with no disposal check.
fn bitmaps(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    scene::get_object_ivar(this, "bitmap_array")
}

fn update(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let tilemap = tilemap::record_of(ruby, this, TILEMAP_VX_TYPE.as_ptr())?;
    objects(ruby)?.update(tilemap);
    Ok(ruby.qnil().as_value())
}

/// `viewport=`: one object, nil or a `Viewport` — the record's layers move to
/// the new viewport's scene (or the screen's) and the RGSS1 child list follows
/// (`ViewportElement::setViewport`).
fn viewport_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let tilemap = tilemap::record_of(ruby, this, TILEMAP_VX_TYPE.as_ptr())?;
    let args = binding::scan(ruby, argv, "o")?;
    let argument = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
    let viewport = if argument.is_nil() {
        std::ptr::null_mut()
    } else {
        scene::checked(ruby, argument, Kind::Viewport)?
    };
    let scene_record = if viewport.is_null() {
        scene::screen_scene()
    } else {
        scene::viewport_scene(viewport)
    };
    let join_child = !viewport.is_null() && scene::rgss_version() == 1;
    // As in `set_object`: the instance variable must not be what fails after
    // the record already points at the new scene.
    scene::check_frozen(this)?;
    objects(ruby)?.set_viewport(tilemap, scene_record, join_child);
    scene::ivar_set(this, "viewport", argument)?;
    Ok(argument)
}

/// `viewport`: the instance variable (the same Ruby object `viewport=` took).
fn viewport(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    scene::get_object_ivar(this, "viewport")
}

// ==== Tilemap::BitmapArray ================================================

/// `Tilemap::BitmapArray#[]=`: the bitmap into the slot (`scene::set_bitmap_at`'s
/// rules: an out of range index is ignored, and a view with no element answers
/// without storing).
fn bitmaps_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    // SAFETY: the type is this module's static.
    let tilemap = unsafe { typed::data_of_type(this.as_raw(), BITMAP_ARRAY_TYPE.as_ptr()) };
    if tilemap.is_null() {
        return Ok(this);
    }
    let args = binding::scan(ruby, argv, "io")?;
    let index = args.int(0);
    let bitmap_value = args.value(1).unwrap_or_else(|| ruby.qnil().as_value());
    let bitmap = scene::checked(ruby, bitmap_value, Kind::Bitmap)?;
    objects(ruby)?.set_bitmap_at(tilemap, Kind::BitmapArray, index, bitmap);
    let list = scene::ivar_get(this, "array")?;
    if let Some(list) = magnus::RArray::from_value(list) {
        list.store(index as isize, bitmap_value)?;
    }
    Ok(this)
}

/// `Tilemap::BitmapArray#[]`: out of range is nil; otherwise the `array`
/// variable's entry.
fn bitmaps_get(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    let index = args.int(0);
    if !(0..VX_BITMAPS).contains(&index) {
        return Ok(ruby.qnil().as_value());
    }
    let list = scene::ivar_get(this, "array")?;
    match magnus::RArray::from_value(list) {
        Some(list) => list.entry(index as isize),
        None => Ok(ruby.qnil().as_value()),
    }
}

/// Defines RGSS2/3's `Tilemap` and its `BitmapArray`, in the order
/// `tilemapVXBindingInit` defined them: the tilemap, then the nested view. The
/// flags table is `flags` from RGSS3 and `passages` in RGSS2.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let klass = ruby.define_class("Tilemap", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a
    // tilemap that holds no record yet.
    unsafe { rb_sys::rb_define_alloc_func(klass.as_raw(), Some(allocate_tilemap)) };

    klass.define_method("dispose", method!(dispose, -1))?;
    klass.define_method("disposed?", method!(disposed, -1))?;
    klass.define_method("initialize", method!(initialize, -1))?;
    klass.define_method("bitmaps", method!(bitmaps, -1))?;
    klass.define_method("update", method!(update, -1))?;
    klass.define_method("viewport", method!(viewport, -1))?;
    klass.define_method("viewport=", method!(viewport_set, -1))?;

    object_property!(
        klass,
        "map_data",
        data_type(),
        reference::MAP_DATA,
        Expected::Engine(ValueKind::Table)
    );
    object_property!(
        klass,
        "flash_data",
        data_type(),
        reference::FLASH_DATA,
        Expected::Engine(ValueKind::Table)
    );
    // The flags table: `passages` in RGSS2, `flags` from RGSS3 on (the C++
    // binding defined one or the other, both the same slot).
    if scene::rgss_version() == 3 {
        object_property!(
            klass,
            "flags",
            data_type(),
            reference::FLAGS,
            Expected::Engine(ValueKind::Table)
        );
    } else {
        object_property!(
            klass,
            "passages",
            data_type(),
            reference::FLAGS,
            Expected::Engine(ValueKind::Table)
        );
    }
    bool_property!(klass, "visible", data_type(), prop::VISIBLE);
    int_property!(klass, "ox", data_type(), prop::OX);
    int_property!(klass, "oy", data_type(), prop::OY);

    let array = klass.define_class("BitmapArray", ruby.class_object())?;
    // SAFETY: as above, for the view.
    unsafe { rb_sys::rb_define_alloc_func(array.as_raw(), Some(allocate_bitmap_array)) };
    array.define_method("[]=", method!(bitmaps_set, -1))?;
    array.define_method("[]", method!(bitmaps_get, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_types_are_distinct_and_named() {
        let tilemap = TILEMAP_VX_TYPE.as_ptr();
        assert_ne!(tilemap, BITMAP_ARRAY_TYPE.as_ptr());
        // SAFETY: both are statics this test owns; Ruby only reads them.
        unsafe {
            let name = std::ffi::CStr::from_ptr((*tilemap).wrap_struct_name);
            assert_eq!(name.to_str().unwrap(), "Tilemap");
            let name = std::ffi::CStr::from_ptr((*BITMAP_ARRAY_TYPE.as_ptr()).wrap_struct_name);
            assert_eq!(name.to_str().unwrap(), "BitmapArray");
        }
        // RGSS1's Tilemap is a type of its own: one of the two classes exists
        // per VM, and neither can be handed the other's record.
        assert_eq!(
            scene::Kind::TilemapVx.name(),
            "Tilemap",
            "the class keeps the name its wrapper had"
        );
    }
}
