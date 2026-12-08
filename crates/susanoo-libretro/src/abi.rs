//! The libretro ABI: the types, the entry-point signatures and the numbers a
//! core speaks to a frontend (`libretro.h`, API version 1).
//!
//! Only what this core uses is here: the game info and the AV info, the six
//! callbacks a frontend hands a core, the video and audio shapes, the joypad
//! with its bitmask, and the environment commands the core calls itself. Every
//! struct is `#[repr(C)]` and every field order is `libretro.h`'s; a frontend
//! built against the real header lays them out the same way.

use std::ffi::c_void;

/// `RETRO_API_VERSION`: the ABI this core speaks.
pub const API_VERSION: u32 = 1;

/// `RETRO_DEVICE_JOYPAD`.
pub const DEVICE_JOYPAD: u32 = 1;

/// `RETRO_DEVICE_ID_JOYPAD_MASK`: `retro_input_state_t`'s answer with every
/// button's bit set at once (`RETRO_ENVIRONMENT_GET_INPUT_BITMASKS`).
pub const DEVICE_ID_JOYPAD_MASK: u32 = 256;

/// `RETRO_DEVICE_ID_JOYPAD_*`, in the order of their bits.
pub mod joypad {
    pub const B: u32 = 0;
    pub const Y: u32 = 1;
    pub const SELECT: u32 = 2;
    pub const START: u32 = 3;
    pub const UP: u32 = 4;
    pub const DOWN: u32 = 5;
    pub const LEFT: u32 = 6;
    pub const RIGHT: u32 = 7;
    pub const A: u32 = 8;
    pub const X: u32 = 9;
    pub const L: u32 = 10;
    pub const R: u32 = 11;
    pub const L2: u32 = 12;
    pub const R2: u32 = 13;
    pub const L3: u32 = 14;
    pub const R3: u32 = 15;
    /// Every button bit a RetroPad has (`16`); the mask is `u16`'s worth.
    pub const BUTTONS: u32 = 16;
}

/// `RETRO_REGION_NTSC`.
pub mod region {
    pub const NTSC: u32 = 0;
}

/// `RETRO_PIXEL_FORMAT_XRGB8888`: the one picture format this core asks for.
pub mod pixel_format {
    pub const XRGB8888: u32 = 1;
}

/// `RETRO_ENVIRONMENT_*`: the commands this core calls. Everything else it
/// needs the frontend to answer comes back through `retro_load_game` or the
/// callbacks; a core does not implement the environment itself.
pub mod environment {
    /// The frontend asked the core to end: the game is over.
    pub const SHUTDOWN: u32 = 7;
    /// `const char **`: the frontend's system directory (the core's data).
    pub const GET_SYSTEM_DIRECTORY: u32 = 9;
    /// `enum retro_pixel_format *`: the software picture's format.
    pub const SET_PIXEL_FORMAT: u32 = 10;
    /// `struct retro_log_callback *`: where the core's log lines go.
    pub const GET_LOG_INTERFACE: u32 = 27;
    /// `const char **`: the frontend's save directory (the core's saves).
    pub const GET_SAVE_DIRECTORY: u32 = 31;
    /// `struct retro_game_geometry *`: the picture's size changed.
    pub const SET_GEOMETRY: u32 = 37;
}

/// `RETRO_LOG_*` (the levels this core writes).
pub mod log_level {
    pub const WARN: u32 = 2;
    pub const ERROR: u32 = 3;
}

/// `retro_environment_t`.
pub type Environment = unsafe extern "C" fn(u32, *mut c_void) -> bool;
/// `retro_video_refresh_t`: XRGB8888 pixels, `pitch` bytes a row.
pub type VideoRefresh = unsafe extern "C" fn(*const c_void, u32, u32, usize);
/// `retro_audio_sample_t`.
pub type AudioSample = unsafe extern "C" fn(i16, i16);
/// `retro_audio_sample_batch_t`: interleaved stereo frames.
pub type AudioSampleBatch = unsafe extern "C" fn(*const i16, usize) -> usize;
/// `retro_input_poll_t`.
pub type InputPoll = unsafe extern "C" fn();
/// `retro_input_state_t`.
pub type InputState = unsafe extern "C" fn(u32, u32, u32, u32) -> i16;
/// `retro_log_printf_t`.
pub type LogPrintf = unsafe extern "C" fn(u32, *const std::ffi::c_char, ...);

/// `struct retro_game_info`.
#[repr(C)]
pub struct GameInfo {
    pub path: *const std::ffi::c_char,
    pub data: *const c_void,
    pub size: usize,
    pub meta: *const std::ffi::c_char,
}

/// `struct retro_game_geometry`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GameGeometry {
    pub base_width: u32,
    pub base_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    /// A `float` in the C header; `f32` is its layout.
    pub aspect_ratio: f32,
}

/// `struct retro_system_timing`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SystemTiming {
    pub fps: f64,
    pub sample_rate: f64,
}

/// `struct retro_system_av_info`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SystemAvInfo {
    pub geometry: GameGeometry,
    pub timing: SystemTiming,
}

/// `struct retro_system_info`.
#[repr(C)]
pub struct SystemInfo {
    pub library_name: *const std::ffi::c_char,
    pub library_version: *const std::ffi::c_char,
    pub valid_extensions: *const std::ffi::c_char,
    pub need_fullpath: bool,
    pub block_extract: bool,
}

/// `struct retro_log_callback`.
#[repr(C)]
pub struct LogCallback {
    pub log: Option<LogPrintf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The layouts a frontend compiled against `libretro.h` assumes. Getting
    /// one wrong is a picture of noise or a crash in the host, not a wrong
    /// value, so they are pinned here.
    #[test]
    fn the_structs_are_libretros() {
        use std::mem::{align_of, offset_of, size_of};
        // 64-bit pointers and size_t; the Android and desktop targets are both.
        if size_of::<*const c_void>() != 8 {
            return;
        }
        assert_eq!(size_of::<GameInfo>(), 32);
        assert_eq!(offset_of!(GameInfo, path), 0);
        assert_eq!(offset_of!(GameInfo, data), 8);
        assert_eq!(offset_of!(GameInfo, size), 16);
        assert_eq!(offset_of!(GameInfo, meta), 24);

        assert_eq!(size_of::<GameGeometry>(), 20);
        assert_eq!(align_of::<GameGeometry>(), 4);
        assert_eq!(offset_of!(GameGeometry, aspect_ratio), 16);

        assert_eq!(size_of::<SystemTiming>(), 16);
        assert_eq!(size_of::<SystemAvInfo>(), 40);
        assert_eq!(offset_of!(SystemAvInfo, timing), 24);
        assert_eq!(align_of::<SystemAvInfo>(), 8);

        assert_eq!(size_of::<SystemInfo>(), 32);
        assert_eq!(offset_of!(SystemInfo, need_fullpath), 24);
        assert_eq!(offset_of!(SystemInfo, block_extract), 25);

        assert_eq!(size_of::<LogCallback>(), 8);
    }
}
