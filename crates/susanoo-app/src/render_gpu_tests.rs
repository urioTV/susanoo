//! The tile ways into the renderer, checked pixel by pixel offscreen.
//!
//! These need a graphics adapter but no window and no Ruby: the device is
//! opened by the renderer itself (see `shadow`), which is how `docs/renderer.md`
//! says the GPU path is tested. Two paths are covered:
//!
//! - a tilemap's atlas (`susanoo_scene::tilemap` + `AtlasOp`), including a
//!   tileset taller than one texture, whose rows the atlas folds into lanes;
//! - the wrapped tileset Infinite Fusion 6.9.2 builds itself in Ruby
//!   (`Data/Scripts/006_Map renderer`): one `Bitmap#blt` per column out of a
//!   mega bitmap, which is a CPU bitmap copied into a texture here.
//!
//! Both use a tileset whose every tile is one flat colour of its own, so a
//! tile that lands in the wrong place cannot pass.

use super::*;
use susanoo_scene::table::Table;
use susanoo_scene::tilemap::{self, AtlasOp, Frame};

/// RGBA rows of a tileset whose every 32x32 tile is one flat, unique colour:
/// the colour says which tile a sample came from, so a wrong atlas position
/// cannot pass.
fn unique_tileset(rows: i32) -> Vec<u8> {
    let width = 256usize;
    let height = rows as usize * 32;
    let mut pixels = vec![0u8; width * height * 4];
    for row in 0..rows as usize {
        for column in 0..8usize {
            let colour = [
                (row & 0xff) as u8,
                (column as u8) * 30 + 5,
                ((row >> 8) & 0xff) as u8 | 0x01,
                255,
            ];
            for y in 0..32 {
                for x in 0..32 {
                    let at = (((row * 32 + y) * width) + column * 32 + x) * 4;
                    pixels[at..at + 4].copy_from_slice(&colour);
                }
            }
        }
    }
    pixels
}

/// The colour a tile of [`unique_tileset`] should be.
fn expected(tile: i32) -> [u8; 4] {
    let index = tile - 48 * 8;
    let (column, row) = (index % 8, index / 8);
    [
        (row & 0xff) as u8,
        (column as u8) * 30 + 5,
        ((row >> 8) & 0xff) as u8 | 0x01,
        255,
    ]
}

/// The pixels of the offscreen target the last `end_frame` drew into.
fn read_target(shadow: &Shadow) -> Vec<u8> {
    use susanoo_render::wgpu;
    let Some(target) = shadow.target.as_ref() else {
        return Vec::new();
    };
    let (width, height) = (target.width, target.height);
    let row = width as usize * 4;
    let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
    let buffer = shadow.gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe readback"),
        size: (padded * height as usize) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = shadow
        .gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("probe readback"),
        });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    shadow.gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = shadow.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let Ok(view) = slice.get_mapped_range() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        out.extend_from_slice(&view[y * padded..y * padded + row]);
    }
    drop(view);
    buffer.unmap();
    out
}

/// What one cell of the target sampled, as its centre pixel.
fn sample(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    let at = (y * width + x) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

fn tilemap_frame<'a>(
    map: &'a Table,
    priorities: &'a Table,
    pixels: &'a [u8],
    size: [i32; 2],
) -> Frame {
    Frame {
        atlas: 1,
        tileset: 0,
        tileset_size: size,
        tileset_pixels: pixels.as_ptr(),
        tileset_pitch: size[0] * 4,
        autotiles: [0; 7],
        autotile_size: [[0; 2]; 7],
        map_data: map as *const Table as *const std::ffi::c_void,
        priorities: priorities as *const Table as *const std::ffi::c_void,
        flash_data: std::ptr::null(),
        scene_rect: [0, 0, 640, 480],
        scene_origin: [0, 0],
        layer: -1,
        inset: 1.0,
        color: [0.0; 4],
        tone: [0.0; 4],
    }
}

/// A map of `w` x `h` cells whose tile is `384 + (x + y * 3) % tiles`.
fn varied_map(w: i32, h: i32, tiles: i32) -> Table {
    let mut map = Table::new(w, h, 1);
    for x in 0..w {
        for y in 0..h {
            let tile = 384 + (x + y * 3).rem_euclid(tiles);
            map.set(tile as i16, x, y, 0);
        }
    }
    map
}

fn run(rows: i32, tiles: i32, max_texture: i32) -> (Vec<[u8; 4]>, Vec<[u8; 4]>, Vec<String>) {
    let pixels = unique_tileset(rows);
    let size = [256, rows * 32];
    let map = varied_map(20, 15, tiles);
    let priorities = Table::new(400, 1, 1);
    let frame = tilemap_frame(&map, &priorities, &pixels, size);

    let mut tilemap = tilemap::Tilemap::default();
    tilemap.set_target(1);
    let ops: Vec<AtlasOp> = tilemap.prepare(&frame, max_texture);
    scene_atlas(&ops);

    let items: Vec<susanoo_scene::item::Item> = tilemap.describe(&frame).to_vec();
    // SAFETY: the user pointers are ignored by the three entries.
    unsafe {
        begin_frame(std::ptr::null_mut(), 640, 480);
        for item in &items {
            draw_quad(std::ptr::null_mut(), &item.quad);
        }
        end_frame(std::ptr::null_mut());
    }

    let mut state = state();
    let State::Open(shadow) = &mut *state else {
        panic!("no offscreen device");
    };
    let target = read_target(shadow);
    let (width, height) = (640usize, 480usize);
    assert_eq!(target.len(), width * height * 4, "readback size");

    let mut wanted = Vec::new();
    let mut got = Vec::new();
    let mut wrong = Vec::new();
    for y in 0..15 {
        for x in 0..20 {
            let tile = map.get(x, y, 0) as i32;
            let want = expected(tile);
            let have = sample(
                &target,
                width,
                (x * 32 + 16) as usize,
                (y * 32 + 16) as usize,
            );
            if have != want {
                wrong.push(format!(
                    "cell {x},{y} tile {tile} want {want:?} have {have:?}"
                ));
            }
            wanted.push(want);
            got.push(have);
        }
    }
    (wanted, got, wrong)
}

/// A small tileset (one lane's worth of rows) is the baseline: every cell must
/// show the tile it named.
#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn a_short_tileset_draws_every_tile_it_names() {
    let (_, _, wrong) = run(8, 60, 4096);
    assert!(wrong.is_empty(), "{} wrong cells: {:?}", wrong.len(), wrong);
}

/// The shape Infinite Fusion's tileset has: 256 x 35968, taller than one
/// texture, so the atlas is folded and the rows come through `CopyPixels`.
#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn a_mega_tileset_draws_every_tile_it_names() {
    for max_texture in [4096, 8192, 16384] {
        let (_, _, wrong) = run(1124, 400, max_texture);
        assert!(
            wrong.is_empty(),
            "max {max_texture}: {} wrong cells: {:?}",
            wrong.len(),
            &wrong[..wrong.len().min(8)]
        );
    }
}

/* ---- Infinite Fusion's tileset wrapper ---------------------------------- */

use susanoo_ruby::bitmap::{self, op};

fn bitmap_request(operation: i32) -> bitmap::Request {
    bitmap::request(operation)
}

/// Runs one bitmap request on the real store, returning the reply's values.
fn run_bitmap(id: i32, request: &bitmap::Request) -> Vec<f64> {
    let reply = crate::bitmap_host::request_host(id, request).expect("bitmap request");
    reply.values.to_vec()
}

fn bitmap_size(id: i32) -> (i32, i32) {
    let mut request = bitmap_request(op::INFO);
    let values = run_bitmap(id, &request);
    let _ = &mut request;
    (values[0] as i32, values[1] as i32)
}

/// `Bitmap.max_size` as the game sees it.
fn max_size() -> i32 {
    let request = bitmap_request(op::INFO);
    run_bitmap(0, &request)[0] as i32
}

fn create_bitmap(width: i32, height: i32, pixels: Option<&[u8]>, in_memory: bool) -> i32 {
    let mut request = bitmap_request(op::CREATE);
    request.rect = [0, 0, width, height];
    request.values[0] = f64::from(u8::from(in_memory));
    if let Some(pixels) = pixels {
        request.data = pixels.as_ptr().cast();
        request.length = pixels.len();
    }
    run_bitmap(0, &request)[0] as i32
}

fn blit_bitmap(dst: i32, dst_rect: [i32; 4], src: i32, src_rect: [i32; 4]) {
    let mut request = bitmap_request(op::BLIT);
    request.source = src;
    request.rect = dst_rect;
    request.other = src_rect;
    request.values[0] = 255.0;
    run_bitmap(dst, &request);
}

fn read_bitmap(id: i32) -> Vec<u8> {
    let (width, height) = bitmap_size(id);
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let mut request = bitmap_request(op::RAW);
    request.length = pixels.len();
    request.result = pixels.as_mut_ptr().cast();
    run_bitmap(id, &request);
    pixels
}

fn free_bitmap(id: i32) {
    let request = bitmap_request(op::FREE);
    run_bitmap(id, &request);
}

/// A tileset whose every tile is one flat, unique colour.
fn unique_tileset_rows(rows: i32) -> Vec<u8> {
    let width = 256usize;
    let height = rows as usize * 32;
    let mut pixels = vec![0u8; width * height * 4];
    for row in 0..rows as usize {
        for column in 0..8usize {
            let colour = [
                (row & 0xff) as u8,
                (column as u8) * 30 + 5,
                ((row >> 8) & 0xff) as u8 | 0x01,
                255,
            ];
            for y in 0..32 {
                for x in 0..32 {
                    let at = (((row * 32 + y) * width) + column * 32 + x) * 4;
                    pixels[at..at + 4].copy_from_slice(&colour);
                }
            }
        }
    }
    pixels
}

fn pixel_at(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    let at = (y * width + x) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn texture_limit_is_available_before_the_shadow_opens() {
    let gpu = probe_on_thread("susanoo-limit-test", || {
        Gpu::new().map_err(|e| e.to_string())
    })
    .expect("GPU probe failed");
    let expected = gpu.device.limits().max_texture_dimension_2d as i32;
    let probed = Mutex::new(Some(gpu));

    assert_eq!(State::Idle.texture_limit(&probed), expected);
    assert!(probed.lock().unwrap().is_some(), "query consumed the probe");
    assert_eq!(
        State::Idle.texture_limit(&Mutex::new(None)),
        UNKNOWN_MAX_TEXTURE
    );
}

/// Infinite Fusion 6.9.2 draws its maps with its own Ruby renderer
/// (`Data/Scripts/006_Map renderer`): a tileset taller than one texture is
/// copied by `TilesetWrapper.wrapTileset` into a wrapped bitmap of
/// `256 * columns` by `max_size`, one `Bitmap#blt` per column, and every tile
/// is then a sprite whose `src_rect` is moved to its column by
/// `getWrappedRect`. This checks that every tile lands where the wrapper
/// looks for it.
#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn a_wrapped_mega_tileset_keeps_every_tile_at_its_wrapped_place() {
    // Open the device first: `Bitmap.max_size` answers the real limit.
    unsafe {
        begin_frame(std::ptr::null_mut(), 64, 64);
        end_frame(std::ptr::null_mut());
    }
    let limit = max_size();
    let max_tex = (limit / 1024) * 1024;
    assert!(max_tex > 0, "no texture limit");

    let rows = (max_tex / 32) * 3 + 100; // three wrapped columns and a bit
    let height = rows * 32;
    let pixels = unique_tileset_rows(rows);
    let source = create_bitmap(256, height, Some(&pixels), true);
    assert!(source > 0, "no source bitmap");
    let request = bitmap_request(op::INFO);
    let values = run_bitmap(source, &request);
    assert_eq!(
        values[2], 1.0,
        "the tileset must live on the CPU (mega), size {}x{}",
        values[0], values[1]
    );

    let columns = (height + max_tex - 1) / max_tex;
    let mut remainder = height % max_tex;
    if remainder == 0 {
        remainder = max_tex;
    }
    let wrapped = create_bitmap(256 * columns, max_tex, None, false);
    assert!(wrapped > 0, "no wrapped bitmap");
    for column in 0..columns {
        let rows_in_column = if column + 1 == columns {
            remainder
        } else {
            max_tex
        };
        blit_bitmap(
            wrapped,
            [column * 256, 0, 256, rows_in_column],
            source,
            [0, column * max_tex, 256, rows_in_column],
        );
    }

    let image = read_bitmap(wrapped);
    let width = (256 * columns) as usize;
    let mut wrong = Vec::new();
    for row in 0..rows {
        for column in 0..8 {
            let (tile_x, tile_y) = ((column * 32) as usize, (row * 32) as usize);
            // `TilesetWrapper.getWrappedRect` for a 32x32 tile.
            let wrap_column = (tile_y as f64 / max_tex as f64).floor() as usize;
            let expected = (wrap_column * 256 + tile_x, tile_y % max_tex as usize);
            let want = [
                (row as usize & 0xff) as u8,
                (column as u8) * 30 + 5,
                (((row as usize) >> 8) & 0xff) as u8 | 0x01,
                255,
            ];
            let have = pixel_at(&image, width, expected.0 + 16, expected.1 + 16);
            if have != want {
                wrong.push(format!(
                    "tile row {row} col {column} should be at {expected:?} want {want:?} have {have:?}"
                ));
            }
        }
    }
    free_bitmap(source);
    free_bitmap(wrapped);
    assert!(
        wrong.is_empty(),
        "{} tiles are not where the wrapper puts them (limit {limit}, columns {columns}): {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(8)]
    );
}

/* ---- the letterbox ambilight, through the presenter --------------------- */

/// Uploads a `frame`-dependent picture as texture 1, draws it on the engine's
/// screen at `width` x `height` and composes the frame (`end_frame`).
fn draw_game_frame(frame: u8, width: i32, height: i32) {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as u32 {
        for x in 0..width as u32 {
            pixels.extend_from_slice(&[
                (x * 3 + frame as u32 * 11) as u8,
                (y * 5 + 20) as u8,
                (frame as u32 * 70 + 15) as u8,
                255,
            ]);
        }
    }
    draw_game_pixels(width, height, &pixels);
}

/// The same, with a two-pixel black and white checker: the highest frequency a
/// frame can carry, so a bar that copied it would be obvious.
fn draw_game_checker(width: i32, height: i32) {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as u32 {
        for x in 0..width as u32 {
            let white = ((x / 2) + (y / 2)) % 2 == 0;
            let level = if white { 255 } else { 0 };
            pixels.extend_from_slice(&[level, level, level, 255]);
        }
    }
    draw_game_pixels(width, height, &pixels);
}

/// Uploads `pixels` as the engine's screen and composes one frame.
fn draw_game_pixels(width: i32, height: i32, pixels: &[u8]) {
    let quad = RenderQuad {
        dst: [0.0, 0.0, width as f32, height as f32],
        src: [0.0, 0.0, width as f32, height as f32],
        tint: [1.0; 4],
        rotation: 0.0,
        origin: [0.0; 2],
        tone: [0.0; 4],
        color: [0.0; 4],
        bush: susanoo_render::NO_BUSH,
        clip: [0, 0, -1, -1],
        texture: 1,
        blend: 1,
        effects: 0,
    };
    // SAFETY: the test passes the pointers and sizes the entries document.
    unsafe {
        upload_texture(std::ptr::null_mut(), 1, width, height, pixels.as_ptr());
        begin_frame(std::ptr::null_mut(), width, height);
        draw_quad(std::ptr::null_mut(), &quad);
        end_frame(std::ptr::null_mut());
    }
}

/// Runs the presenter's composition into an offscreen target and reads it back.
fn present_offscreen(shadow: &mut Shadow, size: (u32, u32), ambilight: bool) -> Vec<u8> {
    set_ambilight(ambilight);
    let target = Target::new(
        &shadow.gpu,
        size.0,
        size.1,
        susanoo_render::wgpu::TextureFormat::Rgba8Unorm,
    );
    assert!(
        shadow.paint_game_picture(
            &target.view,
            susanoo_render::wgpu::TextureFormat::Rgba8Unorm,
            size,
        ),
        "the composed frame must be presentable"
    );
    target.read_rgba(&shadow.gpu)
}

fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

/// Off, on and a second frame, all through `Shadow::paint_game_picture`: the
/// interior must not move by a byte, the bars must change, and a resize must
/// recompute the bars (the repaint after a resize or a pause takes this path).
#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn the_presenter_keeps_the_picture_and_fills_only_the_bars() {
    draw_game_frame(0, 320, 240);
    // The state lock is taken only around the presenter calls: the frame
    // helpers (begin_frame, draw_quad, ...) lock it themselves, so holding it
    // across a second draw_game_frame would deadlock on its own mutex.
    let (off, on) = {
        let mut state = state();
        let State::Open(shadow) = &mut *state else {
            panic!("no offscreen device");
        };
        let off = present_offscreen(shadow, (480, 800), false);
        let on = present_offscreen(shadow, (480, 800), true);
        (off, on)
    };

    let layout = Letterbox::fit([320, 240], [480, 800]);
    assert!(layout.has_bars());
    let (top, bottom) = (layout.dst[1] as u32, (layout.dst[1] + layout.dst[3]) as u32);
    let mut changed_bars = 0;
    for y in 0..800 {
        for x in 0..480 {
            let inside = y >= top && y < bottom;
            let before = pixel(&off, 480, x, y);
            let after = pixel(&on, 480, x, y);
            if inside {
                assert_eq!(before, after, "the picture changed at ({x}, {y})");
            } else if before != after {
                changed_bars += 1;
            }
        }
    }
    assert!(changed_bars > 0, "ambilight did not fill the bars");
    assert_eq!(
        pixel(&off, 480, 20, 20),
        [0, 0, 0, 255],
        "off keeps the top bar black"
    );
    // The glow hugs the picture (the bar's own rows next to it) and is faded
    // away at the window's border, so the bars read as light, not as a second
    // picture.
    let lit = pixel(&on, 480, 20, top - 2);
    assert_ne!(
        lit,
        [0, 0, 0, 255],
        "on fills the top bar next to the picture"
    );
    assert_eq!(
        pixel(&on, 480, 20, 0),
        [0, 0, 0, 255],
        "the fade ends in black at the window's border"
    );
    assert_eq!(
        pixel(&on, 480, 20, 799),
        [0, 0, 0, 255],
        "the fade ends in black at the bottom border too"
    );

    // A second frame: both the interior and the backdrop follow it.
    draw_game_frame(1, 320, 240);
    let (second, resized_off, resized_on) = {
        let mut state = state();
        let State::Open(shadow) = &mut *state else {
            panic!("no offscreen device");
        };
        let second = present_offscreen(shadow, (480, 800), true);
        let resized_off = present_offscreen(shadow, (800, 480), false);
        let resized_on = present_offscreen(shadow, (800, 480), true);
        (second, resized_off, resized_on)
    };
    assert_ne!(
        pixel(&on, 480, 240, 300),
        pixel(&second, 480, 240, 300),
        "the interior follows the new frame"
    );
    assert_ne!(
        pixel(&on, 480, 240, top - 2),
        pixel(&second, 480, 240, top - 2),
        "the backdrop follows the new frame"
    );

    // A resize: the bars now sit left and right, and the picture is still
    // byte-identical to the off path for the new geometry.
    let resized = Letterbox::fit([320, 240], [800, 480]);
    let left = resized.dst[0] as u32;
    let right = (resized.dst[0] + resized.dst[2]) as u32;
    for y in 0..480 {
        for x in 0..800 {
            let inside = x >= left && x < right;
            let before = pixel(&resized_off, 800, x, y);
            let after = pixel(&resized_on, 800, x, y);
            if inside {
                assert_eq!(before, after, "resize changed the picture at ({x}, {y})");
            }
        }
    }
    assert_ne!(
        pixel(&resized_on, 800, left - 2, 40),
        [0, 0, 0, 255],
        "the resized left bar is filled"
    );

    set_ambilight(false);
}

/// The same composition with a two-pixel checker for a frame: the presenter's
/// bars must be one flat glow of the checker's mean, not the checker. That is
/// the whole point of the edge glow, checked where the game actually presents.
#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn the_presenter_shows_a_glow_not_a_readable_copy_of_the_frame() {
    draw_game_checker(320, 240);
    let on = {
        let mut state = state();
        let State::Open(shadow) = &mut *state else {
            panic!("no offscreen device");
        };
        present_offscreen(shadow, (480, 800), true)
    };

    let layout = Letterbox::fit([320, 240], [480, 800]);
    let top = layout.dst[1] as u32;
    // The row next to the picture: half a pixel outside it, lit by the light.
    let y = top - 1;
    let mut low = 255i32;
    let mut high = 0i32;
    for x in 0..480 {
        let lit = pixel(&on, 480, x, y);
        let luma = (lit[0] as i32 + lit[1] as i32 + lit[2] as i32) / 3;
        low = low.min(luma);
        high = high.max(luma);
    }
    // The checker's mean is one half, the glow is `GLOW` of it faded once.
    let want = susanoo_render::GLOW * 0.5 * susanoo_render::fade(0.5, layout.dst[1]) * 255.0;
    assert!(
        (low as f32 - want).abs() <= 20.0 && (high as f32 - want).abs() <= 20.0,
        "the top bar is not the frame's mean: {low}..{high}, want about {want}"
    );
    assert!(
        high - low <= 2,
        "the top bar shows the checker, not a glow: {low}..{high}"
    );
    // Nothing of the frame can be read at the bottom either, and the fade ends
    // in black at the window's border.
    assert_eq!(
        pixel(&on, 480, 240, 0),
        [0, 0, 0, 255],
        "the fade ends in black"
    );

    set_ambilight(false);
}
