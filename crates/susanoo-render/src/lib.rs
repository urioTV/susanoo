//! Susanoo's renderer: the RGSS drawing primitives on `wgpu`.
//!
//! The engine draws with textures and rectangles. Every sprite, bitmap blit,
//! window part, tilemap tile and plane ends up as a textured, tinted quad, so
//! that is the one primitive this crate provides. The engine decides *what* is
//! on screen (composition, z order, clipping); this crate draws it.
//!
//! Vulkan is the first choice and OpenGL ES the fallback: the same pipelines
//! and textures run on either, and only [`gpu`] knows which one this machine
//! gave (see [`gpu::Backend`]).
//!
//! Layout:
//! - [`gpu`] — instance, adapter and device;
//! - [`blend`] — the four RGSS blend modes, in `wgpu` terms and as pure math
//!   ([`blend::blend_pixel`]) so their behaviour is testable without a GPU;
//! - [`bitmap_blend`] — `Bitmap#blt` and `#stretch_blt`, which read the
//!   destination bitmap and so cannot be a fixed blend state;
//! - [`bitmap_filter`] — `Bitmap#hue_change` and `#blur`, whole-bitmap filters
//!   that rewrite the bitmap from its own pixels, in place;
//! - [`quad`] — the quad batch and its instance data;
//! - [`letterbox`] — where the game picture sits in a window, and the edge glow
//!   that can fill the bars around it;
//! - [`target`] — an offscreen target (the engine rendering into a texture, and
//!   the tests);
//! - [`transition`] — `Graphics.transition`, the cross-fade between two frames.
//! - [`surface`] — the swapchain the picture is presented into.
//!
//! The surface is `surface.rs`'s; on Android it is made from the native
//! `ANativeWindow` behind the host's `SurfaceView` (`android_window.rs`).

#![deny(unsafe_code)]

#[cfg(target_os = "android")]
pub mod android_window;
pub mod bitmap_blend;
pub mod bitmap_filter;
pub mod blend;
pub mod gpu;
pub mod letterbox;
pub mod quad;
pub mod renderer;
pub mod surface;
pub mod target;
pub mod transition;

#[cfg(target_os = "android")]
pub use android_window::AndroidWindow;
pub use bitmap_blend::BitmapBlend;
pub use bitmap_filter::BitmapFilter;
pub use blend::BlendMode;
pub use gpu::{Backend, Gpu, GpuError, GpuInfo};
pub use letterbox::{GLOW, Letterbox, SATURATION, ZONES, fade};
pub use quad::{BUSH_ALONG_X, BUSH_UNDER, INVERT, NO_BUSH, Quad, QuadBatch, TextureId};
pub use renderer::{Backdrop, Draw, Filter, Renderer, Texture};
pub use surface::{SurfaceError, WindowSurface};
pub use target::Target;
pub use transition::Transition;
/// The `wgpu` this crate is built on, so callers name the same types.
pub use wgpu;
