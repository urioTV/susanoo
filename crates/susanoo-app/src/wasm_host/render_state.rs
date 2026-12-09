//! Renderer portion of a frame-boundary snapshot. IDs and pixels travel;
//! native objects, bind groups and in-flight command buffers do not.

use super::*;

pub(crate) struct Image {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

pub(crate) struct RenderState {
    pub(crate) next_bitmap: i32,
    pub(crate) screen: Image,
    pub(crate) textures: Vec<(u32, Image)>,
    pub(crate) cpu: Vec<(i32, Image)>,
}

impl Image {
    fn len(width: u32, height: u32) -> Option<usize> {
        if width == 0 || height == 0 {
            return None;
        }
        (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)
    }

    fn checked(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        (Some(rgba.len()) == Self::len(width, height)).then_some(Self {
            width,
            height,
            rgba,
        })
    }

    fn valid(&self, dimension_limit: u32) -> bool {
        self.width <= dimension_limit
            && self.height <= dimension_limit
            && Some(self.rgba.len()) == Self::len(self.width, self.height)
    }
}

pub(crate) fn capture(mut budget: usize) -> Option<RenderState> {
    let mut budget = |w, h| {
        budget = budget.checked_sub(Image::len(w, h)?)?;
        Some(())
    };
    if !CLIPS.lock().ok()?.is_empty() {
        return None;
    }
    let state = state();
    let State::Open(shadow) = &*state else {
        return None;
    };
    let screen = shadow.target.as_ref()?;
    budget(screen.width, screen.height)?;
    let mut textures = Vec::with_capacity(shadow.textures.len());
    let mut cpu = Vec::with_capacity(shadow.cpu.len());
    for (&id, tex) in &shadow.textures {
        budget(tex.width, tex.height)?;
        textures.push((
            id.0,
            Image::checked(tex.width, tex.height, read_texture(&shadow.gpu, tex))?,
        ));
    }
    for (&id, image) in &shadow.cpu {
        budget(image.width, image.height)?;
        cpu.push((
            id,
            Image::checked(image.width, image.height, image.pixels.clone())?,
        ));
    }
    textures.sort_unstable_by_key(|(id, _)| *id);
    cpu.sort_unstable_by_key(|(id, _)| *id);
    Some(RenderState {
        next_bitmap: shadow.next_bitmap,
        screen: Image::checked(screen.width, screen.height, screen.read_rgba(&shadow.gpu))?,
        textures,
        cpu,
    })
}

pub(crate) fn restore(saved: RenderState) -> bool {
    let mut state = state();
    let Some(shadow) = shadow(&mut state) else {
        return false;
    };
    let limit = shadow.gpu.device.limits().max_texture_dimension_2d;
    if !saved.screen.valid(limit) || !(FIRST_BITMAP..FIRST_KEEP).contains(&saved.next_bitmap) {
        return false;
    }
    let mut textures = HashMap::new();
    let mut cpu = HashMap::new();
    for (id, image) in saved.textures {
        if id > i32::MAX as u32 || !image.valid(limit) || textures.contains_key(&TextureId(id)) {
            return false;
        }
        textures.insert(
            TextureId(id),
            Texture::from_rgba(
                &shadow.gpu,
                image.width,
                image.height,
                &image.rgba,
                Filter::Nearest,
            ),
        );
    }
    for (id, image) in saved.cpu {
        if !(FIRST_BITMAP..saved.next_bitmap).contains(&id)
            || !image.valid(u32::MAX)
            || textures.contains_key(&TextureId(id as u32))
            || cpu.contains_key(&id)
        {
            return false;
        }
        cpu.insert(
            id,
            CpuImage {
                width: image.width,
                height: image.height,
                pixels: image.rgba,
            },
        );
    }
    let image = saved.screen;
    let target = Target::new(
        &shadow.gpu,
        image.width,
        image.height,
        susanoo_render::wgpu::TextureFormat::Rgba8Unorm,
    );
    shadow.gpu.queue.write_texture(
        target.texture.as_image_copy(),
        &image.rgba,
        susanoo_render::wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(image.width * 4),
            rows_per_image: Some(image.height),
        },
        susanoo_render::wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        },
    );
    shadow.frame.clear();
    shadow.size = (image.width, image.height);
    shadow.target = Some(target);
    shadow.next_bitmap = saved.next_bitmap;
    shadow.textures = textures;
    shadow.cpu = cpu;
    CLIPS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    true
}
