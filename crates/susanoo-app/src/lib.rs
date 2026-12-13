//! The engine as one library: its modules, its Android entry point and the
//! host application's boundary.
//!
//! Susanoo is one user-facing application. This crate is its *engine*: the
//! RGSS classes, the Ruby VM and script runner, the frame cycle, the audio
//! mixer, the file system and the renderer. The application around it — the
//! launcher, the library, the settings, the on-screen pad, the menus and the
//! window — belongs to the host, which on Android is a Compose activity in its
//! own `:engine` process and talks to this library through
//! [`engine_jni`]'s `dev.susanoo.app.engine.EngineBridge` and nothing else.
//!
//! The engine draws the game and nothing else: the host owns every pixel
//! around it, every menu and every input device. What the engine still asks a
//! window for (a soft keyboard, fullscreen, the screen staying on, a message
//! box) it asks as values in [`window`], and the host polls them.

pub mod archives;
pub mod atlas_codec;
pub mod audio;
mod bitmap_decode;
pub mod bitmap_host;
mod bitmap_marshal;
pub mod bitmap_text;
pub mod companion;
pub mod config_host;
pub mod controller;
pub mod csv_host;
pub mod devices;
pub mod encoding;
pub mod engine;
// The engine settings file (`--mkxpz-config=`): written by the native libretro
// core before `startup_host::run`, and by the WASI host before a guest boots.
pub mod engine_config;
// The JNI half of this module is Android-only; the session's state machine and
// its key tables are cross-platform so the desktop tests cover them. Nothing
// else on the desktop drives a session, hence the allow.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[cfg(not(target_os = "wasi"))]
pub mod engine_jni;
pub mod etc_host;
pub mod event_loop;
pub mod events;
pub mod files;
pub mod font_host;
pub mod fonts;
pub mod frame_host;
// The host that pulls the engine's frames itself (the libretro core).
pub mod frame_sink;
pub mod fs_host;
pub mod graphics_engine;
pub mod graphics_host;
#[cfg(target_os = "wasi")]
pub mod guest;
// The sound card for the guest's 48 kHz mixer: the host's side of the WASI
// boundary, so it exists everywhere the guest can be run (not in the guest).
#[cfg(not(target_os = "wasi"))]
pub mod guest_audio;
pub mod host;
pub mod http_host;
pub mod images;
pub mod input;
pub mod json_host;
#[cfg(not(target_os = "wasi"))]
pub mod main_surface;
pub mod movie_player;
pub mod movies;
pub mod pad_source;
pub mod pause;
pub mod regions;
#[cfg(not(target_os = "wasi"))]
pub mod render;
#[cfg(target_os = "wasi")]
#[path = "render_guest.rs"]
pub mod render;
pub mod render_frame;
pub mod rgss_input;
pub mod ruby_host;
pub mod ruby_tables;
pub mod scene_host;
pub mod shared_host;
pub mod startup_host;
pub mod startup_progress;
pub mod sync_host;
pub mod system_host;
pub mod values_host;
pub mod vfs_host;
#[cfg(all(not(target_os = "wasi"), feature = "wasm-host"))]
pub mod wasm_host;
pub mod window;

/// The library's own version, for the host's diagnostics.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One lock for the tests that change state the whole process shares (the key
/// latch, the pause): a global a test leaves set would park another test's
/// game, and cargo runs them on as many threads as there are cores.
#[cfg(test)]
pub(crate) mod test_lock {
    use std::sync::{Mutex, MutexGuard};

    static SHARED: Mutex<()> = Mutex::new(());

    pub(crate) fn the_shared_state() -> MutexGuard<'static, ()> {
        SHARED.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}
