//! `MkxpzHostEtc` (`susanoo-host-etc.h`): the RGSS value objects `Color`,
//! `Tone` and `Rect`.
//!
//! `etc/etc.cpp` is a facade over these. It keeps a copy of each object's
//! state for the engine, the renderer and the bindings to read; every change
//! is a call here, after which the facade copies the state back. Handles are
//! boxed objects the facade owns from `create`/`clone` until `destroy`.
//!
//! Two details of the C++ are kept exactly, because games and the renderer
//! depend on them:
//!
//! - A `Color` keeps its channels as given and its normalised form is
//!   `channel / 255` of them, never clamped (`Color#set` and the constructor),
//!   while setting one channel clamps that channel's normalised form to
//!   `0..=255`. A `Tone` clamps all four of its normalised channels (red,
//!   green and blue to `-255..=255`, gray to `0..=255`).
//! - The arithmetic is the C++'s, at the same width: `Color` divides in `f64`
//!   and stores the `f32` the renderer reads, `Tone` divides in `f32`
//!   (`(float) clamp(...) / 255`), so the two round differently in the last
//!   bit and still must.
//!
//! No RGSS version is consulted: `rgssVer` appears nowhere in `etc.cpp`, and
//! the values, the clamps and equality are the same in RGSS1, 2 and 3. The one
//! version rule nearby — `==` checks the other object's class from RGSS3 on —
//! is now `crates/susanoo-ruby/src/etc.rs`'s, and the engine's side of it is
//! `binding/value-types.cpp`.

use std::panic::{self, AssertUnwindSafe};

/// The fourth channel of a `Color`, and of a `Tone`: its alpha, and its gray.
const FOURTH: usize = 3;

/// Which of an object's four channels an operation addresses: `MKXPZ_ETC_RED`
/// to `MKXPZ_ETC_ALPHA` (`MKXPZ_ETC_GRAY`), in the order they are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Red,
    Green,
    Blue,
    Fourth,
}

impl Channel {
    /// The channel an index from the ABI names; `None` for anything else,
    /// which the engine never sends.
    pub fn from_abi(index: i32) -> Option<Channel> {
        match index {
            0 => Some(Channel::Red),
            1 => Some(Channel::Green),
            2 => Some(Channel::Blue),
            3 => Some(Channel::Fourth),
            _ => None,
        }
    }

    /// The index this channel is stored at.
    pub fn index(self) -> usize {
        match self {
            Channel::Red => 0,
            Channel::Green => 1,
            Channel::Blue => 2,
            Channel::Fourth => FOURTH,
        }
    }
}

/// Which of a `Rect`'s four fields an operation addresses:
/// `MKXPZ_ETC_X` to `MKXPZ_ETC_HEIGHT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    X,
    Y,
    Width,
    Height,
}

impl Field {
    /// The field an index from the ABI names; `None` for anything else.
    pub fn from_abi(index: i32) -> Option<Field> {
        match index {
            0 => Some(Field::X),
            1 => Some(Field::Y),
            2 => Some(Field::Width),
            3 => Some(Field::Height),
            _ => None,
        }
    }

    /// The index this field is stored at.
    pub fn index(self) -> usize {
        match self {
            Field::X => 0,
            Field::Y => 1,
            Field::Width => 2,
            Field::Height => 3,
        }
    }
}

/// `util.h`'s `clamp`: the value unless it is outside the range. A NaN passes
/// through, as it does there (and so into the normalised form).
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// An RGSS `Color`: four channels as given and the normalised form the
/// renderer reads.
#[derive(Clone, Copy, Debug, Default)]
pub struct Color {
    channels: [f64; 4],
    normalised: [f32; 4],
}

impl Color {
    /// A colour from its four channels (`Color.new`): the normalised form is
    /// `channel / 255`, not clamped.
    pub fn new(channels: [f64; 4]) -> Self {
        let mut color = Color {
            channels,
            normalised: [0.0; 4],
        };
        color.derive();
        color
    }

    /// A colour as an engine object held it before the host installed its
    /// table: both forms, taken as they are.
    pub fn from_state(channels: [f64; 4], normalised: [f32; 4]) -> Self {
        Color {
            channels,
            normalised,
        }
    }

    /// `Color::updateInternal`: `channel / 255` in `f64`, stored as `f32`.
    fn derive(&mut self) {
        for (slot, channel) in self.normalised.iter_mut().zip(self.channels) {
            *slot = (channel / 255.0) as f32;
        }
    }

    /// The channels as given.
    pub fn channels(&self) -> [f64; 4] {
        self.channels
    }

    /// The normalised form, as the renderer reads it.
    pub fn normalised(&self) -> [f32; 4] {
        self.normalised
    }

    /// `Color#set`: the channels as given, the normalised form derived from
    /// them without clamping.
    pub fn set(&mut self, channels: [f64; 4]) {
        self.channels = channels;
        self.derive();
    }

    /// `Color#red=` and the others: the channel as given, its normalised form
    /// clamped to `0..=255`.
    pub fn set_channel(&mut self, channel: Channel, value: f64) {
        let index = channel.index();
        self.channels[index] = value;
        self.normalised[index] = (clamp(value, 0.0, 255.0) / 255.0) as f32;
    }
}

/// `Color#==` and its aliases: the channels as given, the normalised form not
/// compared.
impl PartialEq for Color {
    fn eq(&self, other: &Color) -> bool {
        self.channels == other.channels
    }
}

/// An RGSS `Tone`: four channels as given and the normalised form the renderer
/// reads.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tone {
    channels: [f64; 4],
    normalised: [f32; 4],
}

impl Tone {
    /// A tone from its four channels (`Tone.new`): the normalised form is
    /// clamped, and every value notifies.
    pub fn new(channels: [f64; 4]) -> Self {
        let mut tone = Tone {
            channels,
            normalised: [0.0; 4],
        };
        tone.derive();
        tone
    }

    /// A tone as an engine object held it before the host installed its table.
    pub fn from_state(channels: [f64; 4], normalised: [f32; 4]) -> Self {
        Tone {
            channels,
            normalised,
        }
    }

    /// The normalised form of one channel, as `Tone::updateInternal` and the
    /// setters compute it: clamped, divided in `f32`.
    fn normalised_of(index: usize, value: f64) -> f32 {
        let (min, max) = if index == FOURTH {
            (0.0, 255.0)
        } else {
            (-255.0, 255.0)
        };
        clamp(value, min, max) as f32 / 255.0
    }

    /// `Tone::updateInternal`: every channel clamped, divided in `f32`.
    fn derive(&mut self) {
        for (index, (slot, channel)) in self.normalised.iter_mut().zip(self.channels).enumerate() {
            *slot = Tone::normalised_of(index, channel);
        }
    }

    /// The channels as given.
    pub fn channels(&self) -> [f64; 4] {
        self.channels
    }

    /// The normalised form, as the renderer reads it.
    pub fn normalised(&self) -> [f32; 4] {
        self.normalised
    }

    /// `Tone#set`: the channels as given, the normalised form clamped.
    pub fn set(&mut self, channels: [f64; 4]) {
        self.channels = channels;
        self.derive();
    }

    /// `Tone#red=` and the others: the channel as given, its normalised form
    /// clamped.
    pub fn set_channel(&mut self, channel: Channel, value: f64) {
        let index = channel.index();
        self.channels[index] = value;
        self.normalised[index] = Tone::normalised_of(index, value);
    }
}

/// `Tone#==` and its aliases: the channels as given.
impl PartialEq for Tone {
    fn eq(&self, other: &Tone) -> bool {
        self.channels == other.channels
    }
}

/// An RGSS `Rect`: four integers, stored as given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// x, y, width, height.
    pub fn values(&self) -> [i32; 4] {
        [self.x, self.y, self.width, self.height]
    }

    /// Assigns every field without comparing them: the engine's
    /// `rect = other` and `rect = IntRect(...)`.
    pub fn assign(&mut self, values: [i32; 4]) {
        [self.x, self.y, self.width, self.height] = values;
    }

    /// `Rect#set`: 1 when something changed, which is when the engine
    /// notifies.
    pub fn set(&mut self, values: [i32; 4]) -> bool {
        if self.values() == values {
            return false;
        }
        self.assign(values);
        true
    }

    /// `Rect#x=` and the others: whether the field changed.
    pub fn set_field(&mut self, field: Field, value: i32) -> bool {
        if self.values()[field.index()] == value {
            return false;
        }
        self.assign_field(field, value);
        true
    }

    fn assign_field(&mut self, field: Field, value: i32) {
        match field {
            Field::X => self.x = value,
            Field::Y => self.y = value,
            Field::Width => self.width = value,
            Field::Height => self.height = value,
        }
    }

    /// `Rect#empty`: 1 when the rectangle was not all zeros already. This is
    /// not [`Rect::is_empty`]: a rectangle 0 wide but not zero-valued is
    /// zeroed here (and the engine notifies for it).
    pub fn empty(&mut self) -> bool {
        if self.values() == [0; 4] {
            return false;
        }
        self.assign([0; 4]);
        true
    }

    /// `Rect#empty?`.
    pub fn is_empty(&self) -> bool {
        !(self.width != 0 && self.height != 0)
    }
}

/// `MkxpzHostEtc` from `susanoo-host-etc.h`.
#[repr(C)]
pub struct HostEtc {
    color_create: unsafe extern "C" fn(*const f64, *const f64) -> *mut Color,
    color_clone: unsafe extern "C" fn(*const Color) -> *mut Color,
    color_destroy: unsafe extern "C" fn(*mut Color),
    color_state: unsafe extern "C" fn(*const Color, *mut f64, *mut f64),
    color_set: unsafe extern "C" fn(*mut Color, *const f64),
    color_set_channel: unsafe extern "C" fn(*mut Color, i32, f64),
    color_assign: unsafe extern "C" fn(*mut Color, *const Color),
    color_equals: unsafe extern "C" fn(*const Color, *const Color) -> i32,
    tone_create: unsafe extern "C" fn(*const f64, *const f64) -> *mut Tone,
    tone_clone: unsafe extern "C" fn(*const Tone) -> *mut Tone,
    tone_destroy: unsafe extern "C" fn(*mut Tone),
    tone_state: unsafe extern "C" fn(*const Tone, *mut f64, *mut f64),
    tone_set: unsafe extern "C" fn(*mut Tone, *const f64),
    tone_set_channel: unsafe extern "C" fn(*mut Tone, i32, f64),
    tone_assign: unsafe extern "C" fn(*mut Tone, *const Tone),
    tone_equals: unsafe extern "C" fn(*const Tone, *const Tone) -> i32,
    rect_create: unsafe extern "C" fn(i32, i32, i32, i32) -> *mut Rect,
    rect_clone: unsafe extern "C" fn(*const Rect) -> *mut Rect,
    rect_destroy: unsafe extern "C" fn(*mut Rect),
    rect_state: unsafe extern "C" fn(*const Rect, *mut i32),
    rect_set: unsafe extern "C" fn(*mut Rect, i32, i32, i32, i32) -> i32,
    rect_set_field: unsafe extern "C" fn(*mut Rect, i32, i32) -> i32,
    rect_assign: unsafe extern "C" fn(*mut Rect, i32, i32, i32, i32),
    rect_empty: unsafe extern "C" fn(*mut Rect) -> i32,
    rect_equals: unsafe extern "C" fn(*const Rect, *const Rect) -> i32,
}

/// The table handed to the engine.
pub const HOST_ETC: HostEtc = HostEtc {
    color_create,
    color_clone,
    color_destroy,
    color_state,
    color_set,
    color_set_channel,
    color_assign,
    color_equals,
    tone_create,
    tone_clone,
    tone_destroy,
    tone_state,
    tone_set,
    tone_set_channel,
    tone_assign,
    tone_equals,
    rect_create,
    rect_clone,
    rect_destroy,
    rect_state,
    rect_set,
    rect_set_field,
    rect_assign,
    rect_empty,
    rect_equals,
};

/// Runs `f`, aborting on a panic: unwinding into the engine's C++ is not an
/// option, and a half-changed value object is not one either.
fn guarded<T>(f: impl FnOnce() -> T) -> T {
    panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        crate::host::log("etc: panicked");
        std::process::abort()
    })
}

/// # Safety
/// `values` readable for four.
unsafe fn read_channels(values: *const f64) -> [f64; 4] {
    // SAFETY: as documented.
    unsafe { *values.cast::<[f64; 4]>() }
}

/// # Safety
/// `values` readable for four.
unsafe fn read_normalised(values: *const f64) -> [f32; 4] {
    // SAFETY: as documented.
    let wide = unsafe { *values.cast::<[f64; 4]>() };
    wide.map(|value| value as f32)
}

/// # Safety
/// `out` writable for four.
unsafe fn write_channels(values: [f64; 4], out: *mut f64) {
    // SAFETY: writable for four (see above).
    unsafe { std::ptr::copy_nonoverlapping(values.as_ptr(), out, 4) };
}

/// # Safety
/// `out` writable for four.
unsafe fn write_normalised(values: [f32; 4], out: *mut f64) {
    let wide = values.map(f64::from);
    // SAFETY: writable for four (see above).
    unsafe { std::ptr::copy_nonoverlapping(wide.as_ptr(), out, 4) };
}

/// # Safety
/// `values` and `normalised` readable for four each.
unsafe extern "C" fn color_create(values: *const f64, normalised: *const f64) -> *mut Color {
    // SAFETY: as documented.
    let color = Color::from_state(unsafe { read_channels(values) }, unsafe {
        read_normalised(normalised)
    });
    guarded(|| Box::into_raw(Box::new(color)))
}

/// # Safety
/// `color` is a live handle.
unsafe extern "C" fn color_clone(color: *const Color) -> *mut Color {
    // SAFETY: as documented.
    guarded(|| Box::into_raw(Box::new(unsafe { *color })))
}

/// # Safety
/// `color` is a live handle, not used again.
unsafe extern "C" fn color_destroy(color: *mut Color) {
    if !color.is_null() {
        // SAFETY: as documented; the handle came from Box::into_raw.
        drop(unsafe { Box::from_raw(color) });
    }
}

/// # Safety
/// `color` is a live handle; `values` and `normalised` writable for four each.
unsafe extern "C" fn color_state(color: *const Color, values: *mut f64, normalised: *mut f64) {
    // SAFETY: as documented.
    let color = unsafe { &*color };
    unsafe {
        write_channels(color.channels(), values);
        write_normalised(color.normalised(), normalised);
    }
}

/// # Safety
/// `color` is a live handle; `values` readable for four.
unsafe extern "C" fn color_set(color: *mut Color, values: *const f64) {
    // SAFETY: as documented.
    unsafe { &mut *color }.set(unsafe { read_channels(values) });
}

/// # Safety
/// `color` is a live handle.
unsafe extern "C" fn color_set_channel(color: *mut Color, channel: i32, value: f64) {
    // SAFETY: as documented.
    let color = unsafe { &mut *color };
    if let Some(channel) = Channel::from_abi(channel) {
        color.set_channel(channel, value);
    }
}

/// # Safety
/// `color` and `other` are live handles.
unsafe extern "C" fn color_assign(color: *mut Color, other: *const Color) {
    // SAFETY: as documented.
    let value = unsafe { *other };
    unsafe { *color = value };
}

/// # Safety
/// `color` and `other` are live handles.
unsafe extern "C" fn color_equals(color: *const Color, other: *const Color) -> i32 {
    // SAFETY: as documented.
    i32::from(unsafe { *color } == unsafe { *other })
}

/// # Safety
/// `values` and `normalised` readable for four each.
unsafe extern "C" fn tone_create(values: *const f64, normalised: *const f64) -> *mut Tone {
    // SAFETY: as documented.
    let tone = Tone::from_state(unsafe { read_channels(values) }, unsafe {
        read_normalised(normalised)
    });
    guarded(|| Box::into_raw(Box::new(tone)))
}

/// # Safety
/// `tone` is a live handle.
unsafe extern "C" fn tone_clone(tone: *const Tone) -> *mut Tone {
    // SAFETY: as documented.
    guarded(|| Box::into_raw(Box::new(unsafe { *tone })))
}

/// # Safety
/// `tone` is a live handle, not used again.
unsafe extern "C" fn tone_destroy(tone: *mut Tone) {
    if !tone.is_null() {
        // SAFETY: as documented; the handle came from Box::into_raw.
        drop(unsafe { Box::from_raw(tone) });
    }
}

/// # Safety
/// `tone` is a live handle; `values` and `normalised` writable for four each.
unsafe extern "C" fn tone_state(tone: *const Tone, values: *mut f64, normalised: *mut f64) {
    // SAFETY: as documented.
    let tone = unsafe { &*tone };
    unsafe {
        write_channels(tone.channels(), values);
        write_normalised(tone.normalised(), normalised);
    }
}

/// # Safety
/// `tone` is a live handle; `values` readable for four.
unsafe extern "C" fn tone_set(tone: *mut Tone, values: *const f64) {
    // SAFETY: as documented.
    unsafe { &mut *tone }.set(unsafe { read_channels(values) });
}

/// # Safety
/// `tone` is a live handle.
unsafe extern "C" fn tone_set_channel(tone: *mut Tone, channel: i32, value: f64) {
    // SAFETY: as documented.
    let tone = unsafe { &mut *tone };
    if let Some(channel) = Channel::from_abi(channel) {
        tone.set_channel(channel, value);
    }
}

/// # Safety
/// `tone` and `other` are live handles.
unsafe extern "C" fn tone_assign(tone: *mut Tone, other: *const Tone) {
    // SAFETY: as documented.
    let value = unsafe { *other };
    unsafe { *tone = value };
}

/// # Safety
/// `tone` and `other` are live handles.
unsafe extern "C" fn tone_equals(tone: *const Tone, other: *const Tone) -> i32 {
    // SAFETY: as documented.
    i32::from(unsafe { *tone } == unsafe { *other })
}

unsafe extern "C" fn rect_create(x: i32, y: i32, width: i32, height: i32) -> *mut Rect {
    guarded(|| Box::into_raw(Box::new(Rect::new(x, y, width, height))))
}

/// # Safety
/// `rect` is a live handle.
unsafe extern "C" fn rect_clone(rect: *const Rect) -> *mut Rect {
    // SAFETY: as documented.
    guarded(|| Box::into_raw(Box::new(unsafe { *rect })))
}

/// # Safety
/// `rect` is a live handle, not used again.
unsafe extern "C" fn rect_destroy(rect: *mut Rect) {
    if !rect.is_null() {
        // SAFETY: as documented; the handle came from Box::into_raw.
        drop(unsafe { Box::from_raw(rect) });
    }
}

/// # Safety
/// `rect` is a live handle; `values` writable for four.
unsafe extern "C" fn rect_state(rect: *const Rect, values: *mut i32) {
    // SAFETY: as documented.
    let state = unsafe { &*rect }.values();
    // SAFETY: writable for four (see above).
    unsafe { std::ptr::copy_nonoverlapping(state.as_ptr(), values, 4) };
}

/// # Safety
/// `rect` is a live handle.
unsafe extern "C" fn rect_set(rect: *mut Rect, x: i32, y: i32, width: i32, height: i32) -> i32 {
    // SAFETY: as documented.
    i32::from(unsafe { &mut *rect }.set([x, y, width, height]))
}

/// # Safety
/// `rect` is a live handle.
unsafe extern "C" fn rect_set_field(rect: *mut Rect, field: i32, value: i32) -> i32 {
    // SAFETY: as documented.
    let rect = unsafe { &mut *rect };
    match Field::from_abi(field) {
        Some(field) => i32::from(rect.set_field(field, value)),
        None => 0,
    }
}

/// # Safety
/// `rect` is a live handle.
unsafe extern "C" fn rect_assign(rect: *mut Rect, x: i32, y: i32, width: i32, height: i32) {
    // SAFETY: as documented.
    unsafe { &mut *rect }.assign([x, y, width, height]);
}

/// # Safety
/// `rect` is a live handle.
unsafe extern "C" fn rect_empty(rect: *mut Rect) -> i32 {
    // SAFETY: as documented.
    i32::from(unsafe { &mut *rect }.empty())
}

/// # Safety
/// `rect` and `other` are live handles.
unsafe extern "C" fn rect_equals(rect: *const Rect, other: *const Rect) -> i32 {
    // SAFETY: as documented.
    i32::from(unsafe { *rect } == unsafe { *other })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A live handle, released when the test ends.
    struct Handle<T>(*mut T);

    impl<T> Drop for Handle<T> {
        fn drop(&mut self) {
            // SAFETY: the handle is live and released once.
            unsafe { drop(Box::from_raw(self.0)) };
        }
    }

    /// A colour made the way the facade makes one, with both forms.
    fn color(values: [f64; 4]) -> Handle<Color> {
        let normalised = Color::new(values).normalised().map(f64::from);
        // SAFETY: both arrays are readable for four.
        Handle(unsafe { color_create(values.as_ptr(), normalised.as_ptr()) })
    }

    fn tone(values: [f64; 4]) -> Handle<Tone> {
        let normalised = Tone::new(values).normalised().map(f64::from);
        // SAFETY: both arrays are readable for four.
        Handle(unsafe { tone_create(values.as_ptr(), normalised.as_ptr()) })
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Handle<Rect> {
        // SAFETY: no arguments to get wrong.
        Handle(unsafe { rect_create(x, y, width, height) })
    }

    /// The normalised form the engine would read, as the `f64` the ABI carries.
    fn stored(value: f64) -> f64 {
        f64::from(value as f32)
    }

    #[test]
    fn a_colour_keeps_its_channels_and_never_clamps_them() {
        let color = color([0.0; 4]);
        // SAFETY: live handle, fixed sizes.
        unsafe {
            color_set(color.0, [300.0, -5.0, 128.0, 255.0].as_ptr());
            let (mut values, mut norm) = ([0.0; 4], [0.0; 4]);
            color_state(color.0, values.as_mut_ptr(), norm.as_mut_ptr());
            assert_eq!(values, [300.0, -5.0, 128.0, 255.0], "as given");
            assert_eq!(
                norm,
                [
                    stored(300.0 / 255.0),
                    stored(-5.0 / 255.0),
                    stored(128.0 / 255.0),
                    1.0
                ],
                "channel / 255, unclamped"
            );
        }
    }

    #[test]
    fn a_single_colour_channel_clamps_its_normalised_form_only() {
        let color = color([10.0, 20.0, 30.0, 40.0]);
        // SAFETY: live handle.
        unsafe {
            color_set_channel(color.0, 0, 300.0);
            color_set_channel(color.0, 1, -5.0);
            color_set_channel(color.0, 3, 51.0);
            let (mut values, mut norm) = ([0.0; 4], [0.0; 4]);
            color_state(color.0, values.as_mut_ptr(), norm.as_mut_ptr());
            assert_eq!(values, [300.0, -5.0, 30.0, 51.0], "channels as given");
            assert_eq!(
                norm,
                [1.0, 0.0, stored(30.0 / 255.0), stored(51.0 / 255.0)],
                "clamped to 0..=255 before dividing"
            );
        }
    }

    #[test]
    fn a_tone_clamps_every_normalised_channel() {
        let tone = tone([0.0; 4]);
        // SAFETY: live handle.
        unsafe {
            tone_set(tone.0, [-300.0, 300.0, 128.0, 300.0].as_ptr());
            let (mut values, mut norm) = ([0.0; 4], [0.0; 4]);
            tone_state(tone.0, values.as_mut_ptr(), norm.as_mut_ptr());
            assert_eq!(values, [-300.0, 300.0, 128.0, 300.0], "as given");
            assert_eq!(
                norm,
                [-1.0, 1.0, f64::from(128.0f32 / 255.0), 1.0],
                "rgb -255..=255, gray 0..=255, divided in f32"
            );
        }
    }

    #[test]
    fn a_tone_channel_clamps_before_it_divides() {
        let tone = tone([0.0; 4]);
        // SAFETY: live handle.
        unsafe {
            tone_set_channel(tone.0, 3, -20.0);
            tone_set_channel(tone.0, 0, -400.0);
            let (mut values, mut norm) = ([0.0; 4], [0.0; 4]);
            tone_state(tone.0, values.as_mut_ptr(), norm.as_mut_ptr());
            assert_eq!(values, [-400.0, 0.0, 0.0, -20.0]);
            assert_eq!(norm, [-1.0, 0.0, 0.0, 0.0], "gray clamps at 0");
        }
    }

    #[test]
    fn a_tone_is_created_with_its_clamped_normalised_form() {
        let norm = Tone::new([500.0, -500.0, 0.0, 500.0]).normalised();
        assert_eq!(
            norm,
            [1.0, -1.0, 0.0, 1.0],
            "Tone::updateInternal clamps at every version"
        );
        let colour = Color::new([500.0, -500.0, 0.0, 500.0]).normalised();
        assert_eq!(
            colour,
            [
                (500.0f64 / 255.0) as f32,
                (-500.0f64 / 255.0) as f32,
                0.0,
                (500.0f64 / 255.0) as f32
            ],
            "Color::updateInternal does not clamp"
        );
    }

    #[test]
    fn the_arithmetic_is_the_engines() {
        // Color divides in f64 and stores an f32; Tone divides in f32. For this
        // value the two differ in the last bit, and they must keep differing.
        const SHARED: f64 = 21.529202584013547;
        let wide = (SHARED / 255.0) as f32;
        let narrow = (SHARED as f32) / 255.0;
        assert_ne!(wide, narrow, "the two widths differ for this value");
        assert_eq!(Color::new([SHARED; 4]).normalised()[0], wide);
        assert_eq!(Tone::new([SHARED; 4]).normalised()[0], narrow);
    }

    #[test]
    fn equality_compares_the_channels_only() {
        // The same channels with a different normalised form: what an object
        // made before the table was installed looks like.
        let first = Handle(Box::into_raw(Box::new(Color::from_state(
            [1.0, 2.0, 3.0, 4.0],
            [0.0; 4],
        ))));
        let second = Handle(Box::into_raw(Box::new(Color::new([1.0, 2.0, 3.0, 4.0]))));
        let other = color([1.0, 2.0, 3.0, 5.0]);
        // SAFETY: live handles.
        unsafe {
            assert_eq!(color_equals(first.0, second.0), 1);
            assert_eq!(color_equals(first.0, first.0), 1, "itself");
            assert_eq!(color_equals(first.0, other.0), 0);
        }

        let tones = (
            Handle(Box::into_raw(Box::new(Tone::from_state(
                [1.0; 4], [0.0; 4],
            )))),
            Handle(Box::into_raw(Box::new(Tone::new([1.0; 4])))),
        );
        let third = tone([1.0, 1.0, 1.0, 2.0]);
        // SAFETY: live handles.
        unsafe {
            assert_eq!(tone_equals(tones.0.0, tones.1.0), 1);
            assert_eq!(
                tone_equals(tones.0.0, third.0),
                0,
                "the fourth channel counts"
            );
        }

        let left = rect(1, 2, 3, 4);
        let right = rect(1, 2, 3, 5);
        // SAFETY: live handles.
        unsafe {
            assert_eq!(rect_equals(left.0, left.0), 1);
            assert_eq!(rect_equals(left.0, right.0), 0);
        }
    }

    #[test]
    fn a_rect_notifies_only_when_it_changes() {
        let shape = rect(1, 2, 3, 4);
        // SAFETY: live handles.
        unsafe {
            assert_eq!(rect_set(shape.0, 1, 2, 3, 4), 0, "the same rectangle");
            assert_eq!(rect_set(shape.0, 1, 2, 3, 5), 1);
            assert_eq!(rect_set_field(shape.0, MK_X, 1), 0, "the same field");
            assert_eq!(rect_set_field(shape.0, MK_X, 9), 1);
            assert_eq!(rect_field(shape.0), 9);

            assert_eq!(rect_empty(shape.0), 1);
            assert_eq!(rect_empty(shape.0), 0, "empty already");
            let mut values = [1; 4];
            rect_state(shape.0, values.as_mut_ptr());
            assert_eq!(values, [0; 4]);

            // An assignment reports nothing, even when the fields are equal.
            rect_assign(shape.0, 5, 6, 7, 8);
            rect_state(shape.0, values.as_mut_ptr());
            assert_eq!(values, [5, 6, 7, 8]);
            rect_assign(shape.0, 5, 6, 7, 8);
            assert_eq!(rect_field(shape.0), 5);
        }
    }

    /// The indexes the header defines, as the facade passes them.
    const MK_X: i32 = 0;

    fn rect_field(rect: *const Rect) -> i32 {
        let mut values = [0; 4];
        // SAFETY: a live handle, writable for four.
        unsafe { rect_state(rect, values.as_mut_ptr()) };
        values[0]
    }

    /// `Rect#empty` zeroed a rectangle that is 0 wide, while `empty?` calls
    /// it empty already: both are the engine's, unchanged.
    #[test]
    fn empty_zeroes_a_rectangle_that_is_only_zero_wide() {
        let shape = rect(10, 20, 0, 5);
        // SAFETY: a live handle.
        unsafe {
            assert_eq!(rect_empty(shape.0), 1, "not all zeros, so it is zeroed");
            let mut values = [1; 4];
            rect_state(shape.0, values.as_mut_ptr());
            assert_eq!(values, [0; 4]);
            assert_eq!(rect_empty(shape.0), 0, "all zeros now");
        }
        assert!(Rect::new(10, 20, 0, 5).is_empty(), "but already `empty?`");
    }

    #[test]
    fn a_rect_is_empty_without_a_width_or_a_height() {
        assert!(Rect::new(0, 0, 0, 4).is_empty());
        assert!(Rect::new(0, 0, 4, 0).is_empty());
        assert!(!Rect::new(0, 0, 4, 4).is_empty());
        assert!(Rect::default().is_empty());
        assert!(
            !Rect::new(0, 0, -1, -1).is_empty(),
            "a negative size is not empty"
        );
    }

    #[test]
    fn a_clone_and_an_assignment_carry_the_whole_state() {
        let source = color([9.0, 8.0, 7.0, 6.0]);
        // SAFETY: live handles.
        unsafe {
            color_set_channel(source.0, 0, 1000.0);
            let copy = Handle(color_clone(source.0));
            let (mut a, mut b) = ([0.0; 4], [0.0; 4]);
            color_state(source.0, a.as_mut_ptr(), b.as_mut_ptr());
            let (mut c, mut d) = ([0.0; 4], [0.0; 4]);
            color_state(copy.0, c.as_mut_ptr(), d.as_mut_ptr());
            assert_eq!((a, b), (c, d), "the clone is the same state");

            let target = color([0.0; 4]);
            color_assign(target.0, source.0);
            let (mut e, mut f) = ([0.0; 4], [0.0; 4]);
            color_state(target.0, e.as_mut_ptr(), f.as_mut_ptr());
            assert_eq!((a, b), (e, f));
            // Assigning onto itself keeps it as it was.
            color_assign(copy.0, copy.0);
            let (mut g, mut h) = ([0.0; 4], [0.0; 4]);
            color_state(copy.0, g.as_mut_ptr(), h.as_mut_ptr());
            assert_eq!((a, b), (g, h));

            let shapes = (rect(1, 2, 3, 4), rect(0, 0, 0, 0));
            let cloned = Handle(rect_clone(shapes.0.0));
            rect_assign(shapes.1.0, 1, 2, 3, 4);
            // SAFETY: live handles.
            assert_eq!(rect_equals(cloned.0, shapes.1.0), 1);
        }
    }

    #[test]
    fn an_unknown_channel_or_field_changes_nothing() {
        let color = color([1.0, 2.0, 3.0, 4.0]);
        let shape = rect(1, 2, 3, 4);
        // SAFETY: live handles.
        unsafe {
            color_set_channel(color.0, 9, 100.0);
            color_set_channel(color.0, -1, 100.0);
            let (mut values, mut norm) = ([0.0; 4], [0.0; 4]);
            color_state(color.0, values.as_mut_ptr(), norm.as_mut_ptr());
            assert_eq!(values, [1.0, 2.0, 3.0, 4.0]);
            assert_eq!(
                norm,
                [
                    stored(1.0 / 255.0),
                    stored(2.0 / 255.0),
                    stored(3.0 / 255.0),
                    stored(4.0 / 255.0)
                ]
            );

            assert_eq!(rect_set_field(shape.0, 7, 100), 0);
            assert_eq!(rect_set_field(shape.0, -1, 100), 0);
            let mut fields = [0; 4];
            rect_state(shape.0, fields.as_mut_ptr());
            assert_eq!(fields, [1, 2, 3, 4]);
        }
    }

    /// `etc.cpp` consults no RGSS version: `rgssVer` appears nowhere in it, so
    /// a Color, a Tone and a Rect must come out the same in RGSS1, 2 and 3. A
    /// version rule added here would have to break this.
    #[test]
    fn the_rgss_version_is_not_consulted() {
        type Values = ([f64; 4], [f32; 4], [f64; 4], [f32; 4], [i32; 4]);
        let states: Vec<Values> = [1, 2, 3]
            .into_iter()
            .map(|version| {
                let mut colour = Color::new([300.0, -5.0, 128.0, 255.0]);
                let mut tone = Tone::new([300.0, -300.0, 0.0, 300.0]);
                let mut shape = Rect::new(1, 2, 3, 4);
                colour.set_channel(Channel::Green, 7.0);
                tone.set_channel(Channel::Fourth, -1.0);
                assert!(shape.set([1, 2, 3, 5]), "version {version} changes it");
                (
                    colour.channels(),
                    colour.normalised(),
                    tone.channels(),
                    tone.normalised(),
                    shape.values(),
                )
            })
            .collect();
        assert_eq!(states[0], states[1], "RGSS1 and RGSS2");
        assert_eq!(states[1], states[2], "RGSS2 and RGSS3");
    }
}
