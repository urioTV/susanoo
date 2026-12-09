//! Native device services for the shared RGSS scene records.

use std::ffi::c_void;

use susanoo_ruby::bitmap::{Reply, Request};
use susanoo_scene::tilemap::AtlasOp;

pub use susanoo_ruby::scene_records::*;

struct Native;

pub(crate) fn install_native() {
    install_environment(&Native);
}

impl SceneEnvironment for Native {
    fn screen_record(&self) -> *mut c_void {
        crate::graphics_engine::screen_record_for_elements()
    }

    fn screen_size(&self) -> [i32; 2] {
        crate::graphics_host::screen_size()
    }

    fn new_texture(&self) -> i32 {
        crate::render_frame::next_texture_id()
    }

    fn free_texture(&self, id: i32) {
        crate::render::free_texture_id(id);
    }

    fn max_texture(&self) -> i32 {
        crate::render::max_texture()
    }

    fn atlas(&self, ops: &[AtlasOp]) {
        crate::render::scene_atlas(ops);
    }

    fn bitmap(&self, id: i32, request: &Request) -> Result<Reply, String> {
        crate::bitmap_host::request_host(id, request)
    }

    fn smooth_scaling(&self) -> [i32; 2] {
        let knobs = crate::config_host::bitmap_knobs();
        [
            knobs.bitmap_smooth_scaling,
            knobs.bitmap_smooth_scaling_down,
        ]
    }

    fn framebuffer_scaling(&self) -> f64 {
        crate::config_host::framebuffer_scaling()
    }

    fn log(&self, message: &str) {
        crate::host::log(message);
    }
}
