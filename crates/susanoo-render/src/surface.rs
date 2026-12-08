//! The window's drawing surface: the swapchain the frame is presented into.
//!
//! `wgpu` builds a surface from anything that offers a window handle
//! (`raw-window-handle`), so this does not care how the platform's window was
//! made: on Android the handle comes from the host's `SurfaceView`
//! (`android_window.rs`). It owns the configuration (format, size, present
//! mode) and keeps it current through resizes and the two ways a swapchain goes
//! stale (`Lost`, `Outdated`).

use crate::gpu::{self, Gpu};

/// Why a surface could not be created.
#[derive(Debug, thiserror::Error)]
pub enum SurfaceError {
    /// The window's handle is not usable by this backend.
    #[error("cannot create a surface for this window: {0}")]
    Create(String),
    /// No format, present mode or alpha mode the adapter and the window agree
    /// on.
    #[error("the window has no usable surface configuration")]
    NoConfiguration,
}

/// A window and the swapchain drawn into it.
pub struct WindowSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    capabilities: wgpu::SurfaceCapabilities,
}

impl WindowSurface {
    /// Creates the surface for `window` and configures it at `width` x
    /// `height`. The window must outlive the surface: `wgpu` keeps its handle.
    pub fn new<W>(gpu: &Gpu, window: W, width: u32, height: u32) -> Result<Self, SurfaceError>
    where
        W: Into<wgpu::SurfaceTarget<'static>>,
    {
        let surface = gpu
            .create_surface(window)
            .map_err(|error| SurfaceError::Create(error.to_string()))?;
        Self::from_surface(gpu, surface, width, height)
    }

    /// Creates the surface for an Android `ANativeWindow` (`Presentation`'s
    /// `Surface`) and configures it, exactly as [`WindowSurface::new`] does for
    /// a window handle.
    #[cfg(target_os = "android")]
    #[allow(unsafe_code)]
    pub fn for_android_window(
        gpu: &Gpu,
        window: crate::AndroidWindow,
        width: u32,
        height: u32,
    ) -> Result<Self, SurfaceError> {
        // SAFETY: the caller guarantees the window outlives the surface.
        let surface = gpu
            .create_surface_unsafe(window)
            .map_err(|error| SurfaceError::Create(error.to_string()))?;
        Self::from_surface(gpu, surface, width, height)
    }

    /// A surface `wgpu` already created, configured from what it reports.
    ///
    /// This is the same choice [`WindowSurface::new`] makes, and the same call
    /// the backend probe makes to prove a device can present at all: a
    /// capability list that no configuration can be built from is a refusal
    /// ([`SurfaceError::NoConfiguration`]), not a surface.
    pub(crate) fn from_surface(
        gpu: &Gpu,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Result<Self, SurfaceError> {
        let capabilities = surface.get_capabilities(&gpu.adapter);
        let config = Self::configure_for(&capabilities, width, height)
            .ok_or(SurfaceError::NoConfiguration)?;
        surface.configure(&gpu.device, &config);
        Ok(Self {
            surface,
            config,
            capabilities,
        })
    }

    /// The configuration for a surface, from what it reports it can do.
    ///
    /// Separate from [`WindowSurface::new`] so the choice is testable without a
    /// window: formats, present mode and alpha mode all depend on the adapter
    /// and the compositor, and getting one wrong is a black window.
    pub fn configure_for(
        capabilities: &wgpu::SurfaceCapabilities,
        width: u32,
        height: u32,
    ) -> Option<wgpu::SurfaceConfiguration> {
        // A backend reports empty lists for a surface it cannot use with this
        // adapter at all (`wgpu`'s `get_capabilities` contract), and an empty
        // alpha list would be indexed below.
        if capabilities.formats.is_empty()
            || capabilities.present_modes.is_empty()
            || capabilities.alpha_modes.is_empty()
        {
            return None;
        }
        let format = gpu::pick_format(capabilities);
        // Fifo is what every compositor has and what the engine's vsync
        // setting means; Mailbox and Immediate only when that is all there is.
        let present_mode = [
            wgpu::PresentMode::Fifo,
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Immediate,
        ]
        .into_iter()
        .find(|mode| capabilities.present_modes.contains(mode))
        .unwrap_or(wgpu::PresentMode::Fifo);
        // An opaque surface avoids a compositor round trip per frame; the
        // game draws its own background in either case.
        let alpha_mode = capabilities
            .alpha_modes
            .iter()
            .copied()
            .find(|mode| *mode == wgpu::CompositeAlphaMode::Opaque)
            .unwrap_or(capabilities.alpha_modes[0]);
        Some(wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            alpha_mode,
            // One image is enough: the engine draws every frame anyway.
            desired_maximum_frame_latency: 2,
            view_formats: vec![format],
            // The default colour space of the chosen format.
            color_space: Default::default(),
        })
    }

    /// The surface's format, which the pipelines must be built for.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// The current size in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// What the surface and adapter can do, for choosing pipelines.
    pub fn capabilities(&self) -> &wgpu::SurfaceCapabilities {
        &self.capabilities
    }

    /// Follows a resize. A zero-sized window (minimised on some platforms) is
    /// ignored: the swapchain keeps its last size until the window is back.
    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if (width, height) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&gpu.device, &self.config);
    }

    /// Takes the next image to draw into.
    ///
    /// `None` means the swapchain had to be rebuilt (the window changed size
    /// or the compositor replaced it) and this frame has nothing to draw into;
    /// the caller should simply skip to the next one, which is what every
    /// `wgpu` example does.
    pub fn acquire(&mut self, gpu: &Gpu) -> Option<wgpu::SurfaceTexture> {
        use wgpu::CurrentSurfaceTexture as Acquired;
        match self.surface.get_current_texture() {
            Acquired::Success(frame) => Some(frame),
            // The image is usable; the swapchain wants reconfiguring, which
            // costs one frame at most and is better done now.
            Acquired::Suboptimal(frame) => {
                self.surface.configure(&gpu.device, &self.config);
                Some(frame)
            }
            Acquired::Outdated | Acquired::Lost => {
                self.surface.configure(&gpu.device, &self.config);
                None
            }
            // Occluded (minimised) or momentarily starved: skip the frame.
            Acquired::Timeout | Acquired::Occluded => None,
            Acquired::Validation => {
                crate::gpu::report("surface: validation error while acquiring a frame");
                None
            }
        }
    }

    /// A view of the frame's image, for the render pass.
    pub fn frame_view(frame: &wgpu::SurfaceTexture) -> wgpu::TextureView {
        frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Capabilities as a compositor would report them.
    fn capabilities(
        formats: &[wgpu::TextureFormat],
        present: &[wgpu::PresentMode],
        alpha: &[wgpu::CompositeAlphaMode],
    ) -> wgpu::SurfaceCapabilities {
        wgpu::SurfaceCapabilities {
            formats: formats.to_vec(),
            present_modes: present.to_vec(),
            alpha_modes: alpha.to_vec(),
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
            // The field set is version dependent; build it from the struct's
            // own default where there is one.
            ..Default::default()
        }
    }

    #[test]
    fn the_swapchain_prefers_an_eight_bit_non_srgb_format() {
        // What Vulkan reports on this machine, and what a compositor that only
        // offers sRGB reports; the first is what we want.
        let vulkan = capabilities(
            &[
                wgpu::TextureFormat::Bgra8Unorm,
                wgpu::TextureFormat::Bgra8UnormSrgb,
            ],
            &[wgpu::PresentMode::Fifo],
            &[wgpu::CompositeAlphaMode::Opaque],
        );
        assert_eq!(gpu::pick_format(&vulkan), wgpu::TextureFormat::Bgra8Unorm);

        let srgb_only = capabilities(
            &[wgpu::TextureFormat::Rgba8UnormSrgb],
            &[wgpu::PresentMode::Fifo],
            &[wgpu::CompositeAlphaMode::Opaque],
        );
        assert_eq!(
            gpu::pick_format(&srgb_only),
            wgpu::TextureFormat::Rgba8UnormSrgb
        );
    }

    #[test]
    fn an_incomplete_capability_list_is_not_a_surface() {
        // What a backend reports for a window it cannot present on: this is
        // the signal the backend fallback reads, so it must be a refusal and
        // never a panic on an empty list.
        let nothing = capabilities(&[], &[], &[]);
        assert!(WindowSurface::configure_for(&nothing, 640, 480).is_none());
        let no_present_mode = capabilities(
            &[wgpu::TextureFormat::Rgba8Unorm],
            &[],
            &[wgpu::CompositeAlphaMode::Opaque],
        );
        assert!(WindowSurface::configure_for(&no_present_mode, 640, 480).is_none());
        let no_alpha_mode = capabilities(
            &[wgpu::TextureFormat::Rgba8Unorm],
            &[wgpu::PresentMode::Fifo],
            &[],
        );
        assert!(WindowSurface::configure_for(&no_alpha_mode, 640, 480).is_none());
        let usable = capabilities(
            &[wgpu::TextureFormat::Rgba8Unorm],
            &[wgpu::PresentMode::Fifo],
            &[wgpu::CompositeAlphaMode::Opaque],
        );
        assert!(WindowSurface::configure_for(&usable, 640, 480).is_some());
    }

    #[test]
    fn a_gles_style_surface_is_configured() {
        // What the emulator's OpenGL ES reports: one RGBA format, only the
        // mailbox present mode, opaque only. Fifo is what the engine's vsync
        // setting means, so the surface takes mailbox rather than refusing.
        let gles = capabilities(
            &[wgpu::TextureFormat::Rgba8Unorm],
            &[wgpu::PresentMode::Mailbox],
            &[wgpu::CompositeAlphaMode::Opaque],
        );
        let config = WindowSurface::configure_for(&gles, 1080, 2404).expect("a configuration");
        assert_eq!(config.format, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(config.present_mode, wgpu::PresentMode::Mailbox);
        assert_eq!(config.alpha_mode, wgpu::CompositeAlphaMode::Opaque);
        assert_eq!((config.width, config.height), (1080, 2404));
    }

    #[test]
    fn an_unusual_format_is_taken_rather_than_refused() {
        let odd = capabilities(
            &[wgpu::TextureFormat::Rgb10a2Unorm],
            &[wgpu::PresentMode::Fifo],
            &[wgpu::CompositeAlphaMode::Opaque],
        );
        assert_eq!(gpu::pick_format(&odd), wgpu::TextureFormat::Rgb10a2Unorm);
    }
}
