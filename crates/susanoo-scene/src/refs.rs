//! The objects a scene element points at: what the engine's facade used to keep
//! as a plain pointer (`SpritePrivate::bitmap`, `::srcRect`, ...), and what the
//! element's frame is gathered from each time it draws.
//!
//! They are the engine's own objects — a `Bitmap *` handle
//! (`runtime/mkxp-z/src/display/bitmap.h`, the host bitmap's id) and the host's
//! `Rect`/`Color`/`Tone` (`crates/susanoo-app/src/etc_host.rs`) — held the way
//! the engine's `Color *` and `Rect *` were held: as an address, never
//! dereferenced here. Whoever made the object owns it (the Ruby object whose
//! typed data holds it, or the facade for the objects the engine makes for
//! itself); an element only names it, which is exactly why a disposed bitmap
//! stays attached and the frame skips it, as it did in C++.

/// The bitmap a sprite or a plane draws (`Sprite#bitmap`, `Plane#bitmap`).
pub const BITMAP: i32 = 0;
/// The pattern a sprite draws over its bitmap (`Sprite#pattern`).
pub const PATTERN: i32 = 1;
/// A sprite's source rectangle (`Sprite#src_rect`), the host's `Rect`.
pub const SRC_RECT: i32 = 2;
/// A sprite's or a plane's mixed-in colour (`Sprite#color`), the host's
/// `Color`.
pub const COLOR: i32 = 3;
/// A sprite's or a plane's tone (`Sprite#tone`), the host's `Tone`.
pub const TONE: i32 = 4;
/// A viewport's rectangle (`Viewport#rect`), the host's `Rect`. It is the
/// box its children are clipped to and the source of the scene geometry they
/// are laid out in.
pub const RECT: i32 = 5;
/// A window's skin (`Window#windowskin`), a `Bitmap *`.
pub const WINDOWSKIN: i32 = 6;
/// A window's contents (`Window#contents`), a `Bitmap *`.
pub const CONTENTS: i32 = 7;
/// A window's cursor rectangle (`Window#cursor_rect`), the host's `Rect`.
pub const CURSOR_RECT: i32 = 8;
/// A tilemap's tileset (`Tilemap#tileset`), a `Bitmap *`.
pub const TILESET: i32 = 9;
/// A tilemap's autotiles, the seven `Tilemap#autotiles` slots, a `Bitmap *`
/// each (`AUTOTILE_0` is index 0).
pub const AUTOTILE_0: i32 = 10;
pub const AUTOTILE_1: i32 = 11;
pub const AUTOTILE_2: i32 = 12;
pub const AUTOTILE_3: i32 = 13;
pub const AUTOTILE_4: i32 = 14;
pub const AUTOTILE_5: i32 = 15;
pub const AUTOTILE_6: i32 = 16;
/// A tilemap's map (`Tilemap#map_data`), the host's `Table`.
pub const MAP_DATA: i32 = 17;
/// A tilemap's flashing tiles (`Tilemap#flash_data`), the host's `Table`.
pub const FLASH_DATA: i32 = 18;
/// A tilemap's priorities (`Tilemap#priorities`), the host's `Table`.
pub const PRIORITIES: i32 = 19;
/// A VX tilemap's nine images (`Tilemap#bitmap_array[i]`): A1..A5 and B..E, a
/// `Bitmap *` each (`VX_BITMAP_0` is index 0).
pub const VX_BITMAP_0: i32 = 20;
pub const VX_BITMAP_1: i32 = 21;
pub const VX_BITMAP_2: i32 = 22;
pub const VX_BITMAP_3: i32 = 23;
pub const VX_BITMAP_4: i32 = 24;
pub const VX_BITMAP_5: i32 = 25;
pub const VX_BITMAP_6: i32 = 26;
pub const VX_BITMAP_7: i32 = 27;
pub const VX_BITMAP_8: i32 = 28;
/// A VX tilemap's flags (`Tilemap#flags`), the host's `Table`.
pub const FLAGS: i32 = 29;

/// The objects an element can point at: one address each, 0 for none.
///
/// Not a `Bitmap` or a `Rect`: the scene crate has no business knowing what
/// they are, only that the engine's side can turn one into a texture or four
/// numbers. The host does that, when it gathers a frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refs {
    bitmap: usize,
    pattern: usize,
    src_rect: usize,
    color: usize,
    tone: usize,
    rect: usize,
    windowskin: usize,
    contents: usize,
    cursor_rect: usize,
    tileset: usize,
    autotiles: [usize; 7],
    map_data: usize,
    flash_data: usize,
    priorities: usize,
    vx_bitmaps: [usize; 9],
    flags: usize,
}

impl Refs {
    /// The object `which` names, 0 for none and for a number that is not a
    /// reference.
    pub fn get(&self, which: i32) -> usize {
        match which {
            BITMAP => self.bitmap,
            PATTERN => self.pattern,
            SRC_RECT => self.src_rect,
            COLOR => self.color,
            TONE => self.tone,
            RECT => self.rect,
            WINDOWSKIN => self.windowskin,
            CONTENTS => self.contents,
            CURSOR_RECT => self.cursor_rect,
            TILESET => self.tileset,
            AUTOTILE_0..=AUTOTILE_6 => self.autotiles[(which - AUTOTILE_0) as usize],
            MAP_DATA => self.map_data,
            FLASH_DATA => self.flash_data,
            PRIORITIES => self.priorities,
            VX_BITMAP_0..=VX_BITMAP_8 => self.vx_bitmaps[(which - VX_BITMAP_0) as usize],
            FLAGS => self.flags,
            _ => 0,
        }
    }

    /// Names `handle` as the object `which` is, with no rule of its own: the
    /// caller has already decided (a bitmap-valued property has one, see
    /// [`crate::sprite::Sprite::set_bitmap`] and
    /// [`crate::window::Window::set_bitmap`]). Answers whether `which` is a
    /// reference at all.
    pub fn set(&mut self, which: i32, handle: usize) -> bool {
        let slot = match which {
            BITMAP => &mut self.bitmap,
            PATTERN => &mut self.pattern,
            SRC_RECT => &mut self.src_rect,
            COLOR => &mut self.color,
            TONE => &mut self.tone,
            RECT => &mut self.rect,
            WINDOWSKIN => &mut self.windowskin,
            CONTENTS => &mut self.contents,
            CURSOR_RECT => &mut self.cursor_rect,
            TILESET => &mut self.tileset,
            AUTOTILE_0..=AUTOTILE_6 => &mut self.autotiles[(which - AUTOTILE_0) as usize],
            MAP_DATA => &mut self.map_data,
            FLASH_DATA => &mut self.flash_data,
            PRIORITIES => &mut self.priorities,
            VX_BITMAP_0..=VX_BITMAP_8 => &mut self.vx_bitmaps[(which - VX_BITMAP_0) as usize],
            FLAGS => &mut self.flags,
            _ => return false,
        };
        *slot = handle;
        true
    }
}

/// A bitmap as one frame needs it: the host renderer's texture (0 when it
/// cannot have one) and the size the source rectangle is clamped to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bitmap {
    pub texture: i32,
    pub size: [i32; 2],
}

/// What the host resolved of an element's references for one frame: the frame's
/// numbers, which the C++ `Sprite::draw` and `Plane::draw` gathered from their
/// own fields before they handed the frame over.
///
/// The scene keeps the references ([`Refs`]); turning one into a texture, four
/// ints or four channels is the host's business, because the objects they name
/// are its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resolved {
    /// The bitmap's texture and size. `None` when there is no bitmap, when it
    /// was disposed, or when it cannot be a texture at all (a mega bitmap):
    /// the frame draws nothing, exactly where the C++ returned before it filled
    /// one.
    pub bitmap: Option<Bitmap>,
    /// A sprite's source rectangle: x, y, width, height.
    pub src_rect: [i32; 4],
    /// The `color` channels, 0..255 (an alpha of 0 meaning "no colour").
    pub color: [f64; 4],
    /// The `tone` channels: rgb -255..255, the fourth (grey) 0..255.
    pub tone: [f64; 4],
    /// Whether a sprite's pattern is set and still alive.
    pub pattern: bool,
    /// The configuration's bitmap smoothing, up and down (0 nearest, 1
    /// bilinear).
    pub smooth: [i32; 2],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reference_has_its_own_slot() {
        let mut refs = Refs::default();
        assert_eq!(refs, Refs::default());
        for (index, which) in [
            BITMAP,
            PATTERN,
            SRC_RECT,
            COLOR,
            TONE,
            RECT,
            WINDOWSKIN,
            CONTENTS,
            CURSOR_RECT,
            TILESET,
            AUTOTILE_0,
            AUTOTILE_1,
            AUTOTILE_2,
            AUTOTILE_3,
            AUTOTILE_4,
            AUTOTILE_5,
            AUTOTILE_6,
            MAP_DATA,
            FLASH_DATA,
            PRIORITIES,
            VX_BITMAP_0,
            VX_BITMAP_1,
            VX_BITMAP_2,
            VX_BITMAP_3,
            VX_BITMAP_4,
            VX_BITMAP_5,
            VX_BITMAP_6,
            VX_BITMAP_7,
            VX_BITMAP_8,
            FLAGS,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(refs.get(which), 0);
            assert!(refs.set(which, 0x1000 + index));
        }
        assert_eq!(refs.get(BITMAP), 0x1000);
        assert_eq!(refs.get(PATTERN), 0x1001);
        assert_eq!(refs.get(SRC_RECT), 0x1002);
        assert_eq!(refs.get(COLOR), 0x1003);
        assert_eq!(refs.get(TONE), 0x1004);
        assert_eq!(refs.get(RECT), 0x1005);
        assert_eq!(refs.get(WINDOWSKIN), 0x1006);
        assert_eq!(refs.get(CONTENTS), 0x1007);
        assert_eq!(refs.get(CURSOR_RECT), 0x1008);
        assert_eq!(refs.get(TILESET), 0x1009);
        assert_eq!(refs.get(AUTOTILE_0), 0x100a);
        assert_eq!(refs.get(AUTOTILE_6), 0x1010);
        assert_eq!(refs.get(MAP_DATA), 0x1011);
        assert_eq!(refs.get(FLASH_DATA), 0x1012);
        assert_eq!(refs.get(PRIORITIES), 0x1013);
        assert_eq!(refs.get(VX_BITMAP_0), 0x1014);
        assert_eq!(refs.get(VX_BITMAP_8), 0x101c);
        assert_eq!(refs.get(FLAGS), 0x101d);
    }

    /// The numbers are `MKXPZ_SCENE_REF_*` in the old host ABI: a viewport's
    /// rectangle is the sixth slot, appended after the five Sprite and Plane
    /// use, a window's three slots come after it, a tilemap's eleven after
    /// those, and a VX tilemap's ten after them.
    #[test]
    fn the_numbers_are_the_headers() {
        assert_eq!(
            [
                BITMAP,
                PATTERN,
                SRC_RECT,
                COLOR,
                TONE,
                RECT,
                WINDOWSKIN,
                CONTENTS,
                CURSOR_RECT,
                TILESET,
                AUTOTILE_0,
                AUTOTILE_1,
                AUTOTILE_2,
                AUTOTILE_3,
                AUTOTILE_4,
                AUTOTILE_5,
                AUTOTILE_6,
                MAP_DATA,
                FLASH_DATA,
                PRIORITIES,
                VX_BITMAP_0,
                VX_BITMAP_1,
                VX_BITMAP_2,
                VX_BITMAP_3,
                VX_BITMAP_4,
                VX_BITMAP_5,
                VX_BITMAP_6,
                VX_BITMAP_7,
                VX_BITMAP_8,
                FLAGS,
            ],
            [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
                23, 24, 25, 26, 27, 28, 29
            ]
        );
    }

    #[test]
    fn an_unknown_number_is_not_a_reference() {
        let mut refs = Refs::default();
        assert!(!refs.set(99, 0x2000));
        assert!(!refs.set(-1, 0x2000));
        assert_eq!(refs, Refs::default());
        assert_eq!(refs.get(99), 0);
    }

    #[test]
    fn a_reference_can_be_cleared_again() {
        let mut refs = Refs::default();
        refs.set(BITMAP, 0x3000);
        refs.set(BITMAP, 0);
        assert_eq!(refs.get(BITMAP), 0);
    }
}
