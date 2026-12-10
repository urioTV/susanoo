//! Checked, synchronous access to the native renderer. Guest addresses are
//! wasm32 byte offsets, never host pointers.
//!
//! # The guest's picture
//!
//! A guest never touches a device: it describes a frame and asks the host to
//! show it (`frame_present`). On the standalone Android application that is a
//! present into the `ANativeWindow` of the host's `SurfaceView`, through the
//! same renderer and surface lifecycle the native engine uses
//! (`crate::render::present_guest_frame`, `main_surface`): the picture goes from
//! the renderer's device to the surface and is never read back into CPU memory.
//! A host without a platform surface (the libretro core, the developer
//! `run_guest` tool) keeps pulling the picture itself, as before.
//!
//! The host owns the surface's lifetime, so two things live here for it:
//! [`repaint`] shows the last composed picture again after the platform surface
//! came back or changed size, and [`surface_renewed`] says whether that is due.
//! Both are no-ops for a host that pulls frames instead. [`install`] is called
//! once when a host installs these imports, which is where the process becomes
//! a guest's host.

use wasmtime::{Caller, Linker, Memory, Result};

use crate::render::{self, RenderQuad, bitmap_api as bitmap, scene};

const GPU: &str = "susanoo_gpu";

/// Marks this process's renderer as a WASI guest's own (`render::guest_host`).
/// A host that installs these imports is stepping the guest and can present its
/// pictures itself; nothing in the guest's imports reaches a frontend's sink.
pub(super) fn install() {
    crate::render::mark_guest_host();
}

/// Shows the last picture the guest composed again after the platform surface
/// was replaced or resized, without stepping the guest. Yes only when a
/// repaint was actually due and reached the surface.
///
/// Host-facing API: the standalone host calls it from its own loop once the
/// guest is stepping. `wasm_host/mod.rs` may re-export it (`pub use gpu::repaint`).
#[allow(dead_code)]
pub fn repaint() -> bool {
    crate::render::repaint_guest_frame()
}

/// Whether the platform surface is missing the guest's last picture (a new
/// surface or a new size): the host calls [`repaint`] then.
#[allow(dead_code)]
pub fn surface_renewed() -> bool {
    crate::render::surface_renewed()
}

fn memory<T>(c: &mut Caller<'_, T>) -> Result<Memory> {
    c.get_export("memory")
        .and_then(|export| export.into_memory())
        .ok_or_else(|| wasmtime::Error::msg("GPU import: no guest memory"))
}

pub(super) fn bytes<'a, T>(c: &'a mut Caller<'_, T>, ptr: u32, len: u32) -> Result<&'a [u8]> {
    let mem = memory(c)?;
    let start = ptr as usize;
    let end = start.checked_add(len as usize);
    end.and_then(|end| mem.data(c).get(start..end))
        .ok_or_else(|| wasmtime::Error::msg("GPU import: invalid guest buffer"))
}

pub(super) fn write<T>(c: &mut Caller<'_, T>, ptr: u32, data: &[u8]) -> Result<()> {
    memory(c)?.write(c, ptr as usize, data)?;
    Ok(())
}

fn words<T, const N: usize>(c: &mut Caller<'_, T>, ptr: u32) -> Result<[u32; N]> {
    let raw = bytes(c, ptr, (N * 4) as u32)?;
    Ok(std::array::from_fn(|i| {
        u32::from_le_bytes(raw[i * 4..][..4].try_into().expect("one word"))
    }))
}

fn rgba_size(w: i32, h: i32) -> Option<usize> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    (len <= super::MEMORY_LIMIT).then_some(len)
}

fn quad<T>(c: &mut Caller<'_, T>, ptr: u32) -> Result<RenderQuad> {
    let v = words::<T, 34>(c, ptr)?;
    let f = |i: usize| f32::from_bits(v[i]);
    let four = |i: usize| std::array::from_fn(|j| f(i + j));
    Ok(RenderQuad {
        dst: four(0),
        src: four(4),
        tint: four(8),
        rotation: f(12),
        origin: [f(13), f(14)],
        tone: four(15),
        color: four(19),
        bush: four(23),
        clip: std::array::from_fn(|j| v[27 + j] as i32),
        texture: v[31] as i32,
        blend: v[32] as i32,
        effects: v[33],
    })
}

pub(super) fn link<T: 'static>(linker: &mut Linker<T>) -> Result<()> {
    install();
    linker.func_wrap(
        GPU,
        "bitmap_create",
        |mut c: Caller<'_, T>, w: i32, h: i32, p: u32, n: u32, cpu: i32| -> Result<i32> {
            let len =
                rgba_size(w, h).ok_or_else(|| wasmtime::Error::msg("invalid bitmap dimensions"))?;
            let pixels = match (p, n) {
                (0, 0) => None,
                (_, n) if n as usize == len => Some(bytes(&mut c, p, n)?),
                _ => return Err(wasmtime::Error::msg("wrong bitmap buffer size")),
            };
            Ok(bitmap::create(w, h, pixels, cpu != 0))
        },
    )?;
    linker.func_wrap(GPU, "bitmap_free", bitmap::free)?;
    linker.func_wrap(
        GPU,
        "bitmap_size",
        |mut c: Caller<'_, T>, id: i32, p: u32| {
            let [w, h] = bitmap::size(id);
            let mut size = [0; 8];
            size[..4].copy_from_slice(&w.to_le_bytes());
            size[4..].copy_from_slice(&h.to_le_bytes());
            write(&mut c, p, &size)
        },
    )?;
    linker.func_wrap(GPU, "bitmap_texture", bitmap::texture)?;
    linker.func_wrap(
        GPU,
        "bitmap_read",
        |mut c: Caller<'_, T>, id: i32, p: u32, n: u32| -> Result<i32> {
            let [w, h] = bitmap::size(id);
            if rgba_size(w, h) != Some(n as usize) {
                return Ok(0);
            }
            let pixels = bitmap::read(id);
            if pixels.len() != n as usize {
                return Ok(0);
            }
            write(&mut c, p, &pixels)?;
            Ok(1)
        },
    )?;
    linker.func_wrap(
        GPU,
        "bitmap_write",
        |mut c: Caller<'_, T>, id: i32, p: u32, n: u32| -> Result<i32> {
            let [w, h] = bitmap::size(id);
            if rgba_size(w, h) != Some(n as usize) {
                return Ok(0);
            }
            Ok(i32::from(bitmap::write(id, bytes(&mut c, p, n)?)))
        },
    )?;
    linker.func_wrap(
        GPU,
        "bitmap_fill",
        |mut c: Caller<'_, T>, id: i32, r: u32, color: u32| -> Result<()> {
            bitmap::fill(
                id,
                words(&mut c, r)?.map(|v| v as i32),
                words(&mut c, color)?.map(f32::from_bits),
            );
            Ok(())
        },
    )?;
    linker.func_wrap(
        GPU,
        "bitmap_gradient",
        |mut c: Caller<'_, T>, id: i32, r: u32, a: u32, b: u32, vertical: i32| -> Result<()> {
            bitmap::gradient(
                id,
                words(&mut c, r)?.map(|v| v as i32),
                words(&mut c, a)?.map(f32::from_bits),
                words(&mut c, b)?.map(f32::from_bits),
                vertical != 0,
            );
            Ok(())
        },
    )?;
    linker.func_wrap(
        GPU,
        "bitmap_copy",
        |mut c: Caller<'_, T>, dst: i32, d: u32, src: i32, s: u32, smooth: i32| -> Result<()> {
            bitmap::copy(
                dst,
                words(&mut c, d)?.map(f32::from_bits),
                src,
                words(&mut c, s)?.map(f32::from_bits),
                smooth != 0,
            );
            Ok(())
        },
    )?;
    linker.func_wrap(
        GPU,
        "bitmap_blend",
        |mut c: Caller<'_, T>,
         dst: i32,
         d: u32,
         src: i32,
         s: u32,
         opacity: f32,
         smooth: i32|
         -> Result<()> {
            bitmap::blend(
                dst,
                words(&mut c, d)?.map(f32::from_bits),
                src,
                words(&mut c, s)?.map(f32::from_bits),
                opacity,
                smooth != 0,
            );
            Ok(())
        },
    )?;
    linker.func_wrap(GPU, "bitmap_hue", bitmap::hue)?;
    linker.func_wrap(GPU, "bitmap_blur", bitmap::blur)?;
    linker.func_wrap(GPU, "bitmap_radial", bitmap::radial)?;
    linker.func_wrap(GPU, "max_texture_size", render::max_texture)?;
    linker.func_wrap(GPU, "texture_free", render::free_texture_id)?;
    linker.func_wrap(
        GPU,
        "atlas",
        |mut c: Caller<'_, T>, p: u32, n: u32| -> Result<()> {
            let mut rows = Vec::new();
            let ops = crate::atlas_codec::decode(bytes(&mut c, p, n)?, &mut rows)
                .ok_or_else(|| wasmtime::Error::msg("invalid atlas operations"))?;
            render::scene_atlas(&ops);
            Ok(())
        },
    )?;
    linker.func_wrap(GPU, "frame_begin", scene::begin)?;
    linker.func_wrap(GPU, "frame_end", scene::end)?;
    linker.func_wrap(
        GPU,
        "frame_quad",
        |mut c: Caller<'_, T>, p: u32| -> Result<()> {
            scene::quad(&quad(&mut c, p)?);
            Ok(())
        },
    )?;
    linker.func_wrap(GPU, "frame_push_clip", |x: i32, y: i32, w: i32, h: i32| {
        scene::push_clip([x, y, w, h])
    })?;
    linker.func_wrap(GPU, "frame_pop_clip", scene::pop_clip)?;
    linker.func_wrap(GPU, "frame_begin_target", scene::begin_target)?;
    linker.func_wrap(GPU, "frame_end_target", scene::end_target)?;
    linker.func_wrap(GPU, "frame_snapshot", scene::snapshot)?;
    linker.func_wrap(GPU, "frame_keep", scene::keep)?;
    linker.func_wrap(GPU, "frame_transition", scene::transition)?;
    linker.func_wrap(GPU, "frame_present", || {
        i32::from(render::present_guest_frame())
    })?;
    linker.func_wrap(GPU, "frame_swap_interval", render::swap_interval)?;
    Ok(())
}
