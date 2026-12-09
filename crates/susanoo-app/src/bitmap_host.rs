//! RGSS Bitmap objects. C++ owns only Ruby-visible references and streams;
//! every bitmap state transition, operation, layout and pixel edit lives here.
//! Never call back into C++ (in particular Ruby) from this module.
use crate::{
    bitmap_decode, bitmap_marshal, bitmap_text, files, font_host, render::bitmap_api as gpu,
};
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{LazyLock, Mutex},
};
use susanoo_core::region::Region;
use susanoo_scene::{
    bitmap::{self as ops, Animation, BltMode},
    bitmap_child as child,
};

/// The requests and replies are `susanoo_ruby::bitmap`'s (they are the engine
/// header's structs, pinned there): the methods of a Ruby `Bitmap` build the
/// same packets the C++ facade sends.
pub use susanoo_ruby::bitmap::{Reply, Request, op};

// Handles remain valid across engine threads; GPU work has its own lock.
static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(Store::default()));
thread_local! {
    static ERROR:RefCell<CString>=RefCell::new(CString::new("Bitmap operation failed").unwrap());
    static PATH:RefCell<CString>=RefCell::new(CString::default());
}
/// `MkxpzHostBitmap` (the old host ABI): the engine's C++ facade calls the store
/// through this table.
#[repr(C)]
pub struct HostBitmap {
    run: unsafe extern "C" fn(c_int, *const Request, *mut Reply) -> c_int,
    error: unsafe extern "C" fn() -> *const c_char,
}
pub const HOST_BITMAP: HostBitmap = HostBitmap {
    run: entry,
    error: last_error,
};
#[derive(Default)]
struct Store {
    objects: HashMap<i32, Bitmap>,
    /// The bitmaps the requests still running have created: they belong to the
    /// outermost one until it ends, and `Transaction` releases them if it fails
    /// (or panics). `create` is the only writer.
    ///
    /// An entry may name a bitmap a request released again (the text draw's
    /// scratch bitmap, a lores that took its twin with it); releasing what is
    /// gone does nothing, and an id is never reused (the renderer counts up), so
    /// a stale entry cannot name somebody else's bitmap.
    created: Vec<i32>,
    /// How many requests are running. A store call nests (a hires twin's op, a
    /// clone of a twin, `Graphics` resetting every bitmap), and only the
    /// outermost request may empty the ledger.
    depth: usize,
}
struct Bitmap {
    size: [i32; 2],
    hires: i32,
    lores: i32,
    animation: Animation,
    frame: i32,
    taint: Region,
    cache: Option<Vec<u8>>,
    child: Option<(i32, child::Child)>,
    /// `Bitmap::changeCount`: every change to the pixels bumps it, and the
    /// tilemaps compare it once a frame instead of subscribing (the C++
    /// `Bitmap::modified` was the same counter).
    changes: u32,
    /// The bitmap's own `Font` object id (`0`: the engine's default font).
    font: i32,
}
impl Bitmap {
    fn new(size: [i32; 2]) -> Self {
        Self {
            size,
            hires: 0,
            lores: 0,
            animation: Animation::new(size),
            frame: -1,
            taint: Region::new(),
            cache: None,
            child: None,
            changes: 0,
            font: 0,
        }
    }
    fn guard_static(&self) -> Result<(), String> {
        if self.animation.is_animated() {
            Err("Operation not supported for animated bitmaps".into())
        } else {
            Ok(())
        }
    }
    fn guard_animated(&self) -> Result<(), String> {
        if self.animation.is_animated() {
            Ok(())
        } else {
            Err("Operation only supported for animated bitmaps".into())
        }
    }
}
fn anim<T>(v: Result<T, ops::AnimError>) -> Result<T, String> {
    v.map_err(|e| format!("Bitmap animation: {e:?}"))
}
unsafe extern "C" fn last_error() -> *const c_char {
    ERROR.with(|e| e.borrow().as_ptr())
}
unsafe extern "C" fn entry(id: i32, request: *const Request, reply: *mut Reply) -> i32 {
    if request.is_null() || reply.is_null() {
        return 0;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: facade passes live packets, and their referenced buffers
        // remain valid until this call returns. No pointer is retained.
        let r = unsafe { &*request };
        let mut out = Reply::default();
        STORE
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .execute(id, r, &mut out)?;
        unsafe {
            *reply = out;
        }
        Ok::<(), String>(())
    }));
    match result {
        Ok(Ok(())) => 1,
        other => {
            let message = match other {
                Ok(Err(e)) => e,
                _ => "Bitmap host panicked".into(),
            };
            ERROR.with(|e| *e.borrow_mut() = CString::new(message.replace('\0', " ")).unwrap());
            0
        }
    }
}
fn text(r: &Request) -> Result<Cow<'_, str>, String> {
    if r.text.is_null() {
        return Ok(Cow::Borrowed(""));
    }
    // Match the font host's replacement policy for legacy invalid UTF-8.
    Ok(unsafe { CStr::from_ptr(r.text) }.to_string_lossy())
}
fn data(r: &Request) -> Result<&[u8], String> {
    if r.length == 0 {
        return Ok(&[]);
    }
    if r.data.is_null() {
        return Err("Missing bitmap pixels".into());
    }
    Ok(unsafe { std::slice::from_raw_parts(r.data.cast(), r.length) })
}
fn f(r: [i32; 4]) -> [f32; 4] {
    r.map(|x| x as f32)
}
#[cfg(test)]
#[path = "bitmap_host_tests.rs"]
mod tests;

fn cr(r: child::IntRect) -> [i32; 4] {
    [r.x, r.y, r.w, r.h]
}

/// What an `MKXPZ_BITMAP_CREATE` asks for: the bitmap's own size, and the
/// hires companion's when the host wants one (`values[1]`, scaled by
/// `values[2]`, the texture scaling factor).
///
/// Split out of `execute` so the sizes can be checked without a device. A
/// create of zero is refused (a script asking for nothing gets the error it
/// got before), and the companion is never under 1x1: with the host's hires
/// scaling on and a factor below 1, a 1x1 bitmap rounds down to 0x0, and a
/// 1x1 bitmap is exactly what every RGSS3 `Window`'s default `contents` is, so
/// every window failed to be built. The C++ made that companion itself and a
/// zero-size one was a broken bitmap rather than a refusal; one pixel is the
/// smallest thing that can stand in for it.
fn create_plan(size: [i32; 2], values: [f64; 8]) -> Result<([i32; 2], Option<[i32; 2]>), String> {
    if size[0] <= 0 || size[1] <= 0 {
        // Which request it was, for the log: the message a script sees stays
        // the one it always got.
        crate::host::log(&format!(
            "bitmap: refused a create of {}x{} (hires factor {})",
            size[0], size[1], values[2]
        ));
        return Err("failed to create bitmap".into());
    }
    let companion =
        (values[1] != 0.0).then(|| size.map(|x| ((x as f64 * values[2]).round() as i32).max(1)));
    Ok((size, companion))
}

/// One request as a transaction: `Store::execute` runs the request in it, and the
/// bitmaps the request creates belong to it until it commits. A request that
/// fails, or panics, frees them on the way out, because its caller only learns an
/// id from the reply it never gets — nothing else could ever release them.
///
/// `mark` is where `Store::created` was when the request started, so a nested
/// request rolls back only its own bitmaps, and the ones a nested request did
/// hand over stay recorded for the request that called it: a failure up there
/// still frees them.
struct Transaction<'a> {
    store: &'a mut Store,
    mark: usize,
    committed: bool,
}

impl<'a> Transaction<'a> {
    fn begin(store: &'a mut Store) -> Self {
        let mark = store.created.len();
        store.depth += 1;
        Self {
            store,
            mark,
            committed: false,
        }
    }

    /// The reply is written. Dropping the transaction after this releases
    /// nothing; the ledger empties when the outermost request ends.
    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.committed {
            // Newest first, as a stack: a lores bitmap takes its hires twin with
            // it, and releasing an id twice does nothing.
            let made = self.store.created.split_off(self.mark);
            for id in made.into_iter().rev() {
                self.store.release(id);
            }
        }
        self.store.depth -= 1;
        if self.store.depth == 0 {
            self.store.created.clear();
        }
    }
}

/* The request body reads the store through the transaction, so that `create`
 * records into it and a nested request starts its own. */
impl std::ops::Deref for Transaction<'_> {
    type Target = Store;
    fn deref(&self) -> &Store {
        self.store
    }
}

impl std::ops::DerefMut for Transaction<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        self.store
    }
}

impl Store {
    fn get(&self, id: i32) -> Result<&Bitmap, String> {
        self.objects
            .get(&id)
            .ok_or_else(|| "Disposed bitmap".into())
    }
    fn get_mut(&mut self, id: i32) -> Result<&mut Bitmap, String> {
        self.objects
            .get_mut(&id)
            .ok_or_else(|| "Disposed bitmap".into())
    }
    /// The decoding half of `LOAD`: the file's bytes as a new bitmap (an
    /// animation when the file has frames). Returns the new id.
    fn load_decoded(&mut self, bytes: &[u8], frame_rate: f32) -> Result<i32, String> {
        let decoded = bitmap_decode::decode(bytes, frame_rate)?;
        if decoded.frames.len() > 1
            && (decoded.size[0] >= gpu::limit() || decoded.size[1] > gpu::limit())
        {
            return Err("Animation too large".into());
        }
        let created = self.create(decoded.size, Some(&decoded.frames[0]), false)?;
        if decoded.frames.len() > 1 {
            self.get_mut(created)?.animation = anim(Animation::from_frames(
                decoded.size,
                decoded.frames,
                decoded.fps,
                decoded.looping,
            ))?;
        }
        Ok(created)
    }

    fn create(&mut self, size: [i32; 2], pixels: Option<&[u8]>, cpu: bool) -> Result<i32, String> {
        let [w, h] = size;
        if w <= 0 || h <= 0 {
            crate::host::log(&format!("bitmap: refused a create of {w}x{h}"));
            return Err("failed to create bitmap".into());
        }
        let id = gpu::create(w, h, pixels, cpu);
        if id == 0 {
            return Err("Failed to allocate bitmap".into());
        }
        let mut b = Bitmap::new(size);
        if pixels.is_some() {
            b.taint = Region::from_rect(0, 0, w, h);
        }
        self.objects.insert(id, b);
        Ok(self.made(id))
    }

    /// Records a bitmap as the running request's: the request frees it unless it
    /// commits. `create` is the only caller, and this record is what makes a
    /// failed request atomic.
    fn made(&mut self, id: i32) -> i32 {
        self.created.push(id);
        id
    }
    fn modified(&mut self, id: i32) {
        if let Some(b) = self.objects.get_mut(&id) {
            b.cache = None;
            b.changes = b.changes.wrapping_add(1);
        }
        for b in self.objects.values_mut() {
            if let Some((parent, child)) = &mut b.child
                && *parent == id
            {
                child.mark_parent_modified();
            }
        }
    }

    /// `Bitmap::dispose` and `~Bitmap` (the C++ `releaseResources` +
    /// `afterDispose`): the host forgets the pixels, a lores bitmap whose
    /// hires twin was this one stops naming it, and the hires twin is disposed
    /// with it — whether Ruby owns that twin or the lores did, which is the
    /// only difference the C++ `assumingRubyGC` made. A second release of a
    /// gone bitmap does nothing (the GC may release what `dispose` did).
    fn release(&mut self, id: i32) {
        let Some(bitmap) = self.objects.remove(&id) else {
            return;
        };
        gpu::free(id);
        if bitmap.lores != 0
            && let Some(lores) = self.objects.get_mut(&bitmap.lores)
            && lores.hires == id
        {
            lores.hires = 0;
        }
        if bitmap.hires != 0 {
            self.release(bitmap.hires);
        }
    }

    /// `Graphics.reset`: every live bitmap is disposed, in the order they were
    /// made.
    fn release_all(&mut self) {
        let mut ids: Vec<i32> = self.objects.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            self.release(id);
        }
    }
    fn sync(&mut self, id: i32) -> Result<(), String> {
        let b = self.get_mut(id)?;
        if b.animation.is_animated() {
            let index = b.animation.current_frame_i();
            if index != b.frame {
                if let Some(p) = b.animation.current_frame() {
                    gpu::write(id, p);
                }
                b.frame = index;
                b.cache = None;
            }
        }
        Ok(())
    }
    fn pixels(&mut self, id: i32) -> Result<&[u8], String> {
        self.sync(id)?;
        if self.get(id)?.cache.is_none() {
            let pixels = gpu::read(id);
            self.get_mut(id)?.cache = Some(pixels);
        }
        Ok(self.get(id)?.cache.as_deref().unwrap_or(&[]))
    }
    fn link(&mut self, id: i32, hires: i32) -> Result<(), String> {
        let mut cursor = hires;
        while cursor != 0 {
            if cursor == id {
                return Err("A bitmap cannot form a cycle of hires replacements".into());
            }
            cursor = self.get(cursor)?.hires;
        }
        self.get_mut(id)?.hires = hires;
        if hires != 0 {
            self.get_mut(hires)?.lores = id;
        }
        Ok(())
    }
    fn clone_bitmap(&mut self, id: i32, frame: i32) -> Result<i32, String> {
        if frame > -2 {
            self.get(id)?.guard_animated()?;
        }
        self.sync(id)?;
        let b = self.get(id)?;
        let (size, hires, taint) = (b.size, b.hires, b.taint.clone());
        if !b.animation.is_animated() && gpu::texture(id) != 0 {
            let copy = self.create(size, None, false)?;
            let rect = [0.0, 0.0, size[0] as f32, size[1] as f32];
            gpu::copy(copy, rect, id, rect, false);
            self.get_mut(copy)?.taint = taint;
            if hires != 0 {
                let h = self.clone_bitmap(hires, -2)?;
                self.link(copy, h)?;
            }
            return Ok(copy);
        }
        let (animation, pixels) = if b.animation.is_animated() {
            if frame < -1 {
                (
                    Some(anim(Animation::from_frames(
                        size,
                        b.animation.frames().to_vec(),
                        b.animation.fps(),
                        b.animation.looping(),
                    ))?),
                    b.animation.frames()[0].clone(),
                )
            } else {
                let index = if frame < 0 {
                    b.animation.current_frame_i()
                } else {
                    frame.clamp(0, b.animation.num_frames() - 1)
                };
                (None, b.animation.frames()[index as usize].clone())
            }
        } else {
            (None, self.pixels(id)?.to_vec())
        };
        let copy = self.create(size, Some(&pixels), gpu::texture(id) == 0)?;
        self.get_mut(copy)?.taint = taint;
        if let Some(a) = animation {
            self.get_mut(copy)?.animation = a;
        }
        if hires != 0 {
            let h = self.clone_bitmap(hires, -2)?;
            self.link(copy, h)?;
        }
        Ok(copy)
    }
    fn size(&self, id: i32) -> Result<[i32; 2], String> {
        Ok(self.get(id)?.size)
    }
    /// `info()[10]`: the bitmap's width over its lores counterpart's, 1 when
    /// it has none. A text packet scales its outline and shadow by it.
    fn hires_mult(&self, id: i32) -> Result<f32, String> {
        let (width, lores) = {
            let b = self.get(id)?;
            (b.size[0], b.lores)
        };
        if lores == 0 {
            return Ok(1.0);
        }
        Ok((width as f64 / self.size(lores)?[0] as f64) as f32)
    }
    /// The text packet one `drawText` or `textSize` sends, built by
    /// `bitmap_marshal` from this bitmap's state and the `Font` objects the
    /// facade names (`MKXPZ_BITMAP_TEXT*`). The hires counterpart is only
    /// part of a draw, as `textSize` measured the primary font's faces alone.
    fn text_style(&self, id: i32, r: &Request) -> Result<bitmap_text::TextStyle, String> {
        let (size, hires, lores) = {
            let b = self.get(id)?;
            (b.size, b.hires, b.lores)
        };
        let lores_width = if lores != 0 { self.size(lores)?[0] } else { 0 };
        let mult = self.hires_mult(id)?;
        let hires = if r.op == op::TEXT && hires != 0 {
            if r.other[0] == 0 {
                return Err("Invalid text request".into());
            }
            Some(bitmap_marshal::Hires {
                size: self.size(hires)?,
                mult: self.hires_mult(hires)?,
            })
        } else {
            None
        };
        let request = bitmap_marshal::TextRequest::from_packet(r, size, lores_width, mult, hires);
        bitmap_marshal::text_style(&request, &font_host::ObjectFonts)
    }
    fn scaled(&self, id: i32, hires: i32, rect: [i32; 4]) -> Result<[i32; 4], String> {
        ops::scale_rect_to_hires(rect, self.size(id)?, self.size(hires)?)
            .ok_or_else(|| "Invalid bitmap size".into())
    }
    fn taint_add(&mut self, id: i32, r: [i32; 4]) -> Result<(), String> {
        let [x, y, w, h] = ops::normalise(r);
        self.get_mut(id)?.taint.union_rect(x, y, w, h);
        Ok(())
    }
    fn fill(&mut self, id: i32, r: [i32; 4], color: [f32; 4]) -> Result<(), String> {
        self.get(id)?.guard_static()?;
        let hires = self.get(id)?.hires;
        if hires != 0 {
            self.fill(hires, self.scaled(id, hires, r)?, color)?;
        }
        let n = ops::normalise(r);
        gpu::fill(id, n, ops::fill_color(color));
        if ops::fill_clears_taint(color) {
            let [x, y, w, h] = r;
            if self
                .get(id)?
                .taint
                .touches(x, y, x.saturating_add(w), y.saturating_add(h))
            {
                let new = self
                    .get(id)?
                    .taint
                    .subtracted_from(&Region::from_rect(x, y, w, h));
                self.get_mut(id)?.taint = new;
            }
        } else {
            self.taint_add(id, r)?;
        }
        self.modified(id);
        Ok(())
    }
    fn clear(&mut self, id: i32) -> Result<(), String> {
        self.get(id)?.guard_static()?;
        let h = self.get(id)?.hires;
        if h != 0 {
            self.clear(h)?;
        }
        let [w, h] = self.size(id)?;
        gpu::fill(id, [0, 0, w, h], [0.0; 4]);
        self.get_mut(id)?.taint.clear();
        self.modified(id);
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn blit(
        &mut self,
        id: i32,
        src: i32,
        d: [i32; 4],
        s: [i32; 4],
        opacity: i32,
        smooth: bool,
        subtract: bool,
    ) -> Result<(), String> {
        let (dh, sh) = (self.get(id)?.hires, self.get(src)?.hires);
        if dh != 0 {
            return self.blit(dh, src, self.scaled(id, dh, d)?, s, opacity, false, false);
        }
        if sh != 0 {
            return self.blit(id, sh, d, self.scaled(src, sh, s)?, opacity, false, false);
        }
        let mode = if subtract {
            BltMode::KglSubtract
        } else {
            BltMode::Normal
        };
        let Some(plan) =
            ops::blit_plan(s, d, self.size(src)?, self.size(id)?, opacity, smooth, mode)
        else {
            return Ok(());
        };
        self.sync(src)?;
        let [x, y, w, h] = plan.dst;
        let touched = self
            .get(id)?
            .taint
            .touches(x, y, x.saturating_add(w), y.saturating_add(h));
        if plan.subtract {
            let source = self.pixels(src)?.to_vec();
            let mut dest = gpu::read(id);
            ops::kgl_subtract(&mut dest, self.size(id)?, &source, self.size(src)?, &plan);
            gpu::write(id, &dest);
        } else if plan.is_copy(touched) {
            gpu::copy(id, f(plan.dst), src, f(plan.src), plan.smooth);
        } else {
            gpu::blend(id, f(plan.dst), src, f(plan.src), plan.opacity, plan.smooth);
        }
        self.taint_add(id, plan.dst)?;
        self.modified(id);
        Ok(())
    }
    fn get_pixel(&mut self, id: i32, x: i32, y: i32) -> Result<[f64; 4], String> {
        self.get(id)?.guard_static()?;
        let size = self.size(id)?;
        let hires = self.get(id)?.hires;
        if hires != 0 {
            let hs = self.size(hires)?;
            let (w, h) = (hs[0] / size[0], hs[1] / size[1]);
            if w >= 1 && h >= 1 {
                let (x0, y0) = (x * hs[0] / size[0], y * hs[1] / size[1]);
                let mut sum = [0.0; 4];
                let (mut rgb, mut alpha) = (0, 0);
                for xx in x0..(x0 + w).min(hs[0]) {
                    for yy in y0..(y0 + h).min(hs[1]) {
                        let c = self.get_pixel(hires, xx, yy)?;
                        if c[3] >= 1.0 {
                            for i in 0..3 {
                                sum[i] += c[i];
                            }
                            rgb += 1;
                        }
                        sum[3] += c[3];
                        alpha += 1;
                    }
                }
                for item in sum.iter_mut().take(3) {
                    *item = if rgb > 0 { *item / rgb as f64 } else { 0.0 };
                }
                sum[3] = if alpha > 0 {
                    sum[3] / alpha as f64
                } else {
                    0.0
                };
                return Ok(sum);
            }
        }
        if x < 0 || y < 0 || x >= size[0] || y >= size[1] {
            return Ok([0.0; 4]);
        }
        let start = (y as usize * size[0] as usize + x as usize) * 4;
        let bytes = self.pixels(id)?;
        Ok(bytes
            .get(start..start + 4)
            .unwrap_or(&[0; 4])
            .try_into()
            .map(|p: [u8; 4]| p.map(f64::from))
            .unwrap())
    }
    fn set_pixel(&mut self, id: i32, x: i32, y: i32, color: [f64; 4]) -> Result<(), String> {
        self.get(id)?.guard_static()?;
        let size = self.size(id)?;
        let hires = self.get(id)?.hires;
        if hires != 0 {
            let hs = self.size(hires)?;
            let r = [
                x * hs[0] / size[0],
                y * hs[1] / size[1],
                hs[0] / size[0],
                hs[1] / size[1],
            ];
            self.fill(
                hires,
                r,
                color.map(|c| c.clamp(0.0, 255.0) as u8 as f32 / 255.0),
            )?;
        }
        if x < 0 || y < 0 || x >= size[0] || y >= size[1] {
            return Ok(());
        }
        let c = color.map(|c| c.clamp(0.0, 255.0) as u8);
        let ptr = gpu::pixels(id);
        if !ptr.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    c.as_ptr(),
                    ptr.add((y as usize * size[0] as usize + x as usize) * 4),
                    4,
                );
            }
        } else {
            gpu::fill(id, [x, y, 1, 1], c.map(|x| x as f32 / 255.0));
        }
        self.taint_add(id, [x, y, 1, 1])?;
        self.modified(id);
        Ok(())
    }
    /// One request, as a transaction: everything it creates is freed if it does
    /// not reach its reply (see `Transaction`).
    fn execute(&mut self, id: i32, r: &Request, out: &mut Reply) -> Result<(), String> {
        let mut request = Transaction::begin(self);
        request.run(id, r, out)?;
        request.commit();
        Ok(())
    }
}

impl Transaction<'_> {
    /// The body of a request. It reads and writes the store through the
    /// transaction (`Deref`), so `create` records what it made and the reply is
    /// the request's promise that those bitmaps have an owner.
    fn run(&mut self, id: i32, r: &Request, out: &mut Reply) -> Result<(), String> {
        match r.op {
            op::CREATE => {
                let (size, companion) = create_plan([r.rect[2], r.rect[3]], r.values)?;
                let pixels = data(r)?;
                let created = self.create(
                    size,
                    (!pixels.is_empty()).then_some(pixels),
                    r.values[0] != 0.0,
                )?;
                if let Some(companion) = companion {
                    let h = self.create(companion, None, false)?;
                    self.link(created, h)?;
                }
                out.values[0] = created as f64;
            }
            op::LOAD => {
                /* The packet's frame rate is the engine's own when it passes
                 * one (zero says "the Graphics frame rate"): the modules in
                 * this crate read it here rather than through a C++ caller. */
                let frame_rate = if r.values[0] > 0.0 {
                    r.values[0] as f32
                } else {
                    crate::graphics_host::frame_rate() as f32
                };
                out.values[0] = self.load_decoded(data(r)?, frame_rate)? as f64;
            }
            op::LOAD_NAME => {
                let name = text(r)?;
                let frame_rate = r.values[0] as f32;
                match files::load_named(&name, |bytes| self.load_decoded(bytes, frame_rate))? {
                    files::Named::Found(created) => out.values[0] = created as f64,
                    files::Named::NoFile => out.values[1] = susanoo_ruby::bitmap::named::NO_FILE,
                    files::Named::Unreadable => {
                        out.values[1] = susanoo_ruby::bitmap::named::UNREADABLE;
                    }
                }
            }
            op::CLONE => out.values[0] = self.clone_bitmap(id, r.values[0] as i32)? as f64,
            op::FREE => {
                self.release(id);
            }
            op::ALIVE => {
                out.values[0] = (id != 0 && self.objects.contains_key(&id)) as i32 as f64;
            }
            op::DISPOSE_ALL => self.release_all(),
            op::FONT => {
                out.values[0] = self.get(id)?.font as f64;
            }
            op::SET_FONT => {
                self.get_mut(id)?.font = r.source;
            }
            op::INFO => {
                if id == 0 {
                    out.values[0] = gpu::limit() as f64;
                } else {
                    let b = self.get(id)?;
                    out.values[..12].copy_from_slice(&[
                        b.size[0] as f64,
                        b.size[1] as f64,
                        (gpu::texture(id) == 0) as i32 as f64,
                        b.animation.is_animated() as i32 as f64,
                        b.animation.is_playing() as i32 as f64,
                        b.animation.num_frames() as f64,
                        b.animation.current_frame_i() as f64,
                        b.animation.fps() as f64,
                        b.animation.looping() as i32 as f64,
                        b.hires as f64,
                        if b.lores != 0 {
                            b.size[0] as f64 / self.size(b.lores)?[0] as f64
                        } else {
                            1.0
                        },
                        b.changes as f64,
                    ]);
                }
            }
            op::TEXTURE => {
                self.sync(id)?;
                out.values[0] = if self.get(id)?.hires == 0 {
                    gpu::texture(id) as f64
                } else {
                    0.0
                };
            }
            op::PIXELS => {
                self.sync(id)?;
                #[cfg(not(target_os = "wasi"))]
                {
                    out.text = gpu::pixels(id).cast();
                }
                #[cfg(target_os = "wasi")]
                if gpu::texture(id) == 0 {
                    // A mega tileset lives in the host's CPU store. The atlas
                    // reads its cached guest copy, never a native address.
                    let rows = self.pixels(id)?;
                    if !rows.is_empty() {
                        out.text = rows.as_ptr().cast();
                    }
                }
            }
            op::BLIT => {
                let mut dest = r.rect;
                if r.values[3] != 0.0 {
                    dest[2] = r.other[2].saturating_abs();
                    dest[3] = r.other[3].saturating_abs();
                }
                self.blit(
                    id,
                    r.source,
                    dest,
                    r.other,
                    r.values[0] as i32,
                    r.values[1] != 0.0,
                    r.values[2] != 0.0,
                )?;
            }
            op::FILL => self.fill(id, r.rect, std::array::from_fn(|i| r.values[i] as f32))?,
            op::GRADIENT => {
                self.get(id)?.guard_static()?;
                let size = self.size(id)?;
                if ops::gradient_is_empty(r.rect, size) {
                    return Ok(());
                }
                let hires = self.get(id)?.hires;
                if hires != 0 {
                    let mut next = Request {
                        rect: self.scaled(id, hires, r.rect)?,
                        ..*r
                    };
                    next.op = 9;
                    self.execute(hires, &next, &mut Reply::default())?;
                }
                gpu::gradient(
                    id,
                    r.rect,
                    std::array::from_fn(|i| r.values[i] as f32),
                    std::array::from_fn(|i| r.values[i + 4] as f32),
                    r.source != 0,
                );
                self.taint_add(id, r.rect)?;
                self.modified(id);
            }
            op::CLEAR => self.clear(id)?,
            op::BLUR..=op::HUE => {
                self.get(id)?.guard_static()?;
                if r.op == 13 && (r.values[0] as i32).rem_euclid(360) == 0 {
                    return Ok(());
                }
                if r.op == 12 && gpu::texture(id) == 0 {
                    return Err("Operation not supported for mega bitmaps".into());
                }
                let hires = self.get(id)?.hires;
                if hires != 0 {
                    self.execute(hires, r, &mut Reply::default())?;
                    if r.op != 11 {
                        return Ok(());
                    }
                }
                match r.op {
                    op::BLUR => gpu::blur(id),
                    op::RADIAL => {
                        let (a, n) = ops::radial_blur_args(r.values[0] as i32, r.values[1] as i32);
                        gpu::radial(id, a, n);
                    }
                    _ => gpu::hue(id, (r.values[0] as i32).rem_euclid(360) as f32 / 360.0),
                }
                self.modified(id);
            }
            op::GET_PIXEL => {
                out.values[..4].copy_from_slice(&self.get_pixel(id, r.rect[0], r.rect[1])?)
            }
            op::SET_PIXEL => self.set_pixel(
                id,
                r.rect[0],
                r.rect[1],
                std::array::from_fn(|i| r.values[i]),
            )?,
            op::RAW => {
                let size = self.size(id)?;
                if r.length != size[0] as usize * size[1] as usize * 4 || r.result.is_null() {
                    out.values[0] = 0.0;
                } else {
                    let p = self.pixels(id)?;
                    unsafe {
                        std::ptr::copy_nonoverlapping(p.as_ptr(), r.result.cast(), p.len());
                    }
                    out.values[0] = 1.0;
                }
            }
            op::REPLACE => {
                let p = data(r)?;
                if !gpu::write(id, p) {
                    return Err("Replacement bitmap data is not large enough".into());
                }
                let [w, h] = self.size(id)?;
                self.taint_add(id, [0, 0, w, h])?;
                self.modified(id);
            }
            op::SAVE => {
                let name = text(r)?;
                /* `FileSystem::normalize(name, 1, 1)`: the path the C++ facade
                 * wrote to — normalised and absolute, so a script's relative
                 * "Graphics/Pictures/x.png" lands where the host's file system
                 * puts it. */
                let normalized = crate::fs_host::normalized(&name, true)
                    .ok_or_else(|| "Failed to normalize the file path".to_string())?;
                let path = Path::new(normalized.as_str());
                let [w, h] = self.size(id)?;
                let p = self.pixels(id)?;
                match path
                    .extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "jpg" | "jpeg" => crate::images::encode_rgba(path, 2, p, w as u32, h as u32)?,
                    "png" => crate::images::encode_rgba(path, 1, p, w as u32, h as u32)?,
                    _ => image::save_buffer_with_format(
                        path,
                        p,
                        w as u32,
                        h as u32,
                        image::ColorType::Rgba8,
                        image::ImageFormat::Bmp,
                    )
                    .map_err(|e| e.to_string())?,
                }
            }
            op::TEXT | op::TEXT_SIZE => {
                self.get(id)?.guard_static()?;
                let style = self.text_style(id, r)?;
                let text = text(r)?;
                if r.op == op::TEXT_SIZE {
                    let size = unsafe { bitmap_text::size(&style, &text) };
                    for (i, v) in size.iter().enumerate() {
                        out.values[i] = *v as f64;
                    }
                } else if let Some(draw) = unsafe { bitmap_text::draw(&style, &text) }? {
                    let target = if style.flags & bitmap_text::FLAG_HIRES != 0 {
                        self.get(id)?.hires
                    } else {
                        id
                    };
                    let temp = self.create(
                        [draw.width as i32, draw.height as i32],
                        Some(&draw.pixels),
                        true,
                    )?;
                    let result = self.blit(
                        target,
                        temp,
                        draw.dst.map(|v| v as i32),
                        draw.src.map(|v| v as i32),
                        255,
                        draw.smooth,
                        false,
                    );
                    /* Scratch, not a reply: it goes as soon as the blit is done,
                     * and a failed request releasing it again is a no-op. */
                    self.release(temp);
                    result?;
                }
            }
            op::PLAY..=op::ADD_FRAME => {
                let b = self.get_mut(id)?;
                match r.op {
                    op::PLAY => anim(b.animation.play())?,
                    op::STOP => anim(b.animation.stop())?,
                    op::SEEK => {
                        if r.values[1] != 0.0 {
                            anim(b.animation.goto_and_play(r.values[0] as i32))?;
                        } else {
                            anim(b.animation.goto_and_stop(r.values[0] as i32))?;
                        }
                    }
                    op::NEXT => anim(b.animation.next_frame())?,
                    op::PREVIOUS => anim(b.animation.previous_frame())?,
                    op::FPS => b.animation.set_fps(r.values[0] as f32),
                    op::LOOP => b.animation.set_looping(r.values[0] != 0.0),
                    op::ADD_FRAME => {
                        let _ = b;
                        let size = self.size(r.source)?;
                        let p = self.pixels(r.source)?.to_vec();
                        let base = self.pixels(id)?.to_vec();
                        let b = self.get_mut(id)?;
                        anim(b.animation.frame_fits(size))?;
                        if !b.animation.is_animated() {
                            anim(b.animation.create_animated(base, r.values[1] as f32))?;
                        }
                        out.values[0] =
                            anim(b.animation.add_frame(p, size, r.values[0] as i32))? as f64;
                        b.frame = -1;
                    }
                    _ => unreachable!(),
                }
            }
            op::REMOVE_FRAME => {
                let b = self.get_mut(id)?;
                let pixels = anim(b.animation.remove_frame(r.values[0] as i32))?;
                b.frame = -1;
                if let Some(p) = pixels {
                    gpu::write(id, &p);
                }
                self.modified(id);
            }
            op::HIRES => self.link(id, r.source)?,
            op::CHILD_CREATE => {
                let size = self.size(id)?;
                let hires = self.get(id)?.hires;
                let hs = if hires == 0 {
                    [0; 2]
                } else {
                    self.size(hires)?
                };
                let plan = child::plan_spawn(&child::SpawnRequest {
                    parent_width: size[0],
                    parent_height: size[1],
                    has_hires: (hires != 0) as i32,
                    hires_width: hs[0],
                    hires_height: hs[1],
                    max_tex_size: gpu::limit(),
                    screen_width: r.rect[2],
                    screen_height: r.rect[3],
                })
                .map_err(|e| format!("Child bitmap: {e:?}"))?;
                let created = self.create([plan.child_width, plan.child_height], None, false)?;
                self.get_mut(created)?.child = Some((
                    id,
                    child::Child::new(plan.child_width, plan.child_height, size[0], size[1]),
                ));
                if plan.has_hires != 0 {
                    let h = self.create([plan.hires_width, plan.hires_height], None, false)?;
                    self.link(created, h)?;
                }
                if !r.result.is_null() {
                    unsafe {
                        *r.result.cast::<child::Frame>() = child::Frame::initial(size[0], size[1]);
                    }
                }
                out.values[0] = created as f64;
            }
            op::CHILD_UPDATE => {
                if self.get(id)?.child.is_none() {
                    return Ok(());
                }
                if r.data.is_null()
                    || r.result.is_null()
                    || r.length != std::mem::size_of::<child::Frame>()
                {
                    return Err("Invalid child frame".into());
                }
                let frame = unsafe { &*r.data.cast::<child::Frame>() };
                let (parent, child) = self.get_mut(id)?.child.as_mut().unwrap();
                let parent = *parent;
                let update = child.update(frame);
                unsafe {
                    *r.result.cast::<child::Output>() = update.output;
                }
                out.values[0] = 1.0;
                if update.rebuild {
                    self.clear(id)?;
                    for copy in update.copies {
                        self.blit(
                            id,
                            parent,
                            cr(copy.dst),
                            cr(copy.src),
                            copy.opacity,
                            false,
                            false,
                        )?;
                    }
                }
            }
            op::TAINT => {
                let hires = self.get(id)?.hires;
                if hires != 0 {
                    let mut next = *r;
                    let size = self.size(id)?;
                    let hs = self.size(hires)?;
                    next.rect = match r.source {
                        3 => [
                            r.rect[0] * hs[0] / size[0],
                            r.rect[1] * hs[0] / size[0],
                            r.rect[2] * hs[1] / size[1],
                            0,
                        ],
                        4 => [
                            r.rect[0] * hs[1] / size[1],
                            r.rect[1] * hs[1] / size[1],
                            r.rect[2] * hs[0] / size[0],
                            0,
                        ],
                        _ => self.scaled(id, hires, r.rect)?,
                    };
                    self.execute(hires, &next, &mut Reply::default())?;
                    if r.source != 0 {
                        return Ok(());
                    }
                }
                if r.source == 0 {
                    self.taint_add(id, r.rect)?;
                } else {
                    self.get(id)?.guard_static()?;
                    let mut p = gpu::read(id);
                    let size = self.size(id)?;
                    out.values[0] = match r.source {
                        1 => {
                            ops::kgl_invert(&mut p);
                            1
                        }
                        2 => {
                            ops::kgl_compress_alpha(&mut p);
                            1
                        }
                        3 => ops::kgl_shadow_h(
                            &mut p,
                            size,
                            ops::ShadowH {
                                x1: r.rect[0],
                                x2: r.rect[1],
                                y: r.rect[2],
                                soft: r.values[0] != 0.0,
                            },
                        ),
                        4 => ops::kgl_shadow_v(
                            &mut p,
                            size,
                            ops::ShadowV {
                                y1: r.rect[0],
                                y2: r.rect[1],
                                x: r.rect[2],
                                wall: r.values[0] != 0.0,
                                soft: r.values[1] != 0.0,
                            },
                        ),
                        _ => return Err("Unknown bitmap effect".into()),
                    } as f64;
                    gpu::write(id, &p);
                    self.modified(id);
                }
            }
            op::GUARD => {
                let b = self.get(id)?;
                match r.values[0] as i32 {
                    0 => {
                        if gpu::texture(id) == 0 {
                            return Err("Operation not supported for mega bitmaps".into());
                        }
                    }
                    1 => b.guard_static()?,
                    2 => b.guard_animated()?,
                    3 if b.animation.is_playing() => {
                        return Err("Operation not supported while animation is playing".into());
                    }
                    _ => {}
                }
            }
            op::HIRES_PATH => {
                let name = text(r)?;
                let name = if r.values[0] != 0.0 && !name.starts_with("Hires/") {
                    format!("Hires/{name}")
                } else {
                    String::new()
                };
                PATH.with(|p| {
                    *p.borrow_mut() = CString::new(name).unwrap();
                    out.text = p.borrow().as_ptr();
                });
            }
            op::UPDATE => {
                self.get_mut(id)?.animation.update(r.now);
            }
            op::UPDATE_ALL => {
                // Independent per bitmap: each steps its own animation to `now`.
                for bitmap in self.objects.values_mut() {
                    bitmap.animation.update(r.now);
                }
            }
            op::KEEP => {
                gpu::keep(id);
                self.modified(id);
            }
            _ => return Err(format!("Unknown Bitmap command {}", r.op)),
        }
        Ok(())
    }
}

/// One request from the Ruby `Bitmap` methods (`susanoo_ruby::bitmap::Bitmaps`):
/// the same store call the engine's C ABI makes, with a panic caught here (the
/// caller runs inside Ruby's frames).
pub fn request_host(id: i32, packet: &Request) -> Result<Reply, String> {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let mut out = Reply::default();
        STORE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .execute(id, packet, &mut out)?;
        Ok::<Reply, String>(out)
    }));
    match outcome {
        Ok(result) => result,
        Err(_) => Err("Bitmap host panicked".into()),
    }
}

/// The bitmap store the Ruby `Bitmap` methods use
/// (`susanoo_ruby::bitmap::Bitmaps`), installed at startup.
pub struct RubyBitmaps;

impl susanoo_ruby::bitmap::Bitmaps for RubyBitmaps {
    fn run(&self, id: i32, request: &Request) -> Result<Reply, String> {
        request_host(id, request)
    }
    fn knobs(&self) -> susanoo_ruby::bitmap::Knobs {
        crate::config_host::bitmap_knobs()
    }
    fn frame_rate(&self) -> i32 {
        crate::graphics_host::frame_rate()
    }
    fn default_font(&self) -> i32 {
        font_host::default_object()
    }
}

/// The store the Ruby `Bitmap` methods use, installed at startup.
pub static RUBY_BITMAPS: RubyBitmaps = RubyBitmaps;
