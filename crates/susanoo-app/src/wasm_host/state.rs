//! Versioned frame snapshot wire format. Render data is validated separately
//! from guest memory. A caller binds the opaque bytes to a trusted build and
//! immutable game content through the identity in the header.

use std::io::{self, Write};

use super::MEMORY_LIMIT;
use crate::render::wasm_state::{Image, RenderState};

const MAGIC: [u8; 8] = *b"SUSWAS01";
const PAGE: usize = 65536;
const MAX_IMAGES: usize = 65536;

pub(super) struct Snapshot<'a> {
    pub memory: &'a [u8],
    pub clock: u64,
    pub renderer: RenderState,
}

fn integer(out: &mut impl Write, value: u32) -> io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn image(out: &mut impl Write, image: &Image) -> io::Result<()> {
    integer(out, image.width)?;
    integer(out, image.height)?;
    out.write_all(&image.rgba)
}

pub(super) fn write(
    mut out: impl Write,
    identity: &[u8; 32],
    saved: Snapshot<'_>,
) -> io::Result<()> {
    let renderer = saved.renderer;
    let images = renderer.textures.len() + renderer.cpu.len();
    let base = 8 + 32 + 8 + 4 + 4 + 8 + 8;
    let valid = images <= MAX_IMAGES && saved.memory.len().is_multiple_of(PAGE);
    let init = base + saved.memory.len() + renderer.screen.rgba.len();
    let total = renderer
        .textures
        .iter()
        .map(|(_, i)| i)
        .chain(renderer.cpu.iter().map(|(_, i)| i))
        .try_fold(init, |size, image| size.checked_add(12 + image.rgba.len()));
    if !valid || total.is_none_or(|size| size > MEMORY_LIMIT) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "WASM state exceeds budget",
        ));
    }
    out.write_all(&MAGIC)?;
    out.write_all(identity)?;
    out.write_all(&saved.clock.to_le_bytes())?;
    integer(&mut out, saved.memory.len() as u32)?;
    integer(&mut out, renderer.next_bitmap as u32)?;
    integer(&mut out, renderer.textures.len() as u32)?;
    integer(&mut out, renderer.cpu.len() as u32)?;
    image(&mut out, &renderer.screen)?;
    for (id, texture) in renderer.textures {
        integer(&mut out, id)?;
        image(&mut out, &texture)?;
    }
    for (id, bitmap) in renderer.cpu {
        integer(&mut out, id as u32)?;
        image(&mut out, &bitmap)?;
    }
    out.write_all(saved.memory)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn word(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn image(&mut self) -> Option<Image> {
        let width = self.word()?;
        let height = self.word()?;
        if width == 0 || height == 0 {
            return None;
        }
        let len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        Some(Image {
            width,
            height,
            rgba: self.take(len)?.to_vec(),
        })
    }
}

pub(super) fn read<'a>(bytes: &'a [u8], identity: &[u8; 32]) -> Option<Snapshot<'a>> {
    if bytes.len() > MEMORY_LIMIT {
        return None;
    }
    let mut input = Reader(bytes);
    if input.take(MAGIC.len())? != MAGIC || input.take(identity.len())? != identity {
        return None;
    }
    let clock = u64::from_le_bytes(input.take(8)?.try_into().ok()?);
    let mem_len = input.word()? as usize;
    if mem_len == 0 || !mem_len.is_multiple_of(PAGE) || mem_len > input.0.len() {
        return None;
    }
    let next_bitmap = i32::try_from(input.word()?).ok()?;
    let texture_count = input.word()? as usize;
    let cpu_count = input.word()? as usize;
    if texture_count.checked_add(cpu_count)? > MAX_IMAGES {
        return None;
    }
    let screen = input.image()?;
    let mut textures = Vec::new();
    let mut cpu = Vec::new();
    for _ in 0..texture_count {
        textures.push((input.word()?, input.image()?));
    }
    for _ in 0..cpu_count {
        cpu.push((i32::try_from(input.word()?).ok()?, input.image()?));
    }
    (input.0.len() == mem_len).then_some(Snapshot {
        clock,
        memory: input.0,
        renderer: RenderState {
            next_bitmap,
            screen,
            textures,
            cpu,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_state_rejects_wrong_identity_truncated_or_extended_payload() {
        let memory = vec![7; PAGE];
        let screen = Image {
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 255],
        };
        let renderer = RenderState {
            next_bitmap: 1 << 24,
            screen,
            textures: vec![],
            cpu: vec![],
        };
        let identity = [45; 32];
        let mut bytes = vec![];
        write(
            &mut bytes,
            &identity,
            Snapshot {
                memory: &memory,
                clock: 42,
                renderer,
            },
        )
        .unwrap();
        assert_eq!(read(&bytes, &identity).unwrap().clock, 42);
        assert_eq!(read(&bytes, &identity).unwrap().memory, memory);
        assert!(read(&bytes, &[9; 32]).is_none());
        assert!(read(&bytes[..bytes.len() - 1], &identity).is_none());
        bytes.push(0);
        assert!(read(&bytes, &identity).is_none());
    }
}
