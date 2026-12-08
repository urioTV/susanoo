//! The device: a `wgpu` instance, adapter and queue, on Vulkan first and on
//! OpenGL ES when Vulkan cannot draw here.
//!
//! Vulkan is what the renderer is developed against, but it is not always
//! available: a driver may offer no Vulkan device at all, or a device that
//! cannot present on the window (no format, present mode or alpha mode the
//! adapter and the compositor agree on). Both cases are the same answer — try
//! the next [`Backend`] in the run's order — so the renderer opens the *same*
//! pipelines and textures on `wgpu`'s `GL` backend (OpenGL ES on Android)
//! instead. Nothing above this module knows which API won.

use std::sync::Arc;

use crate::renderer::Filter;
use crate::surface::WindowSurface;

/// One graphics API the renderer can be opened on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Backend {
    /// Vulkan: the first choice, on the desktop and on Android.
    Vulkan,
    /// `wgpu`'s `GL` backend: OpenGL ES on Android, OpenGL through EGL on
    /// Linux.
    Gl,
}

/// What a run tries when nothing forces another order: Vulkan, then OpenGL ES.
pub const DEFAULT_ORDER: [Backend; 2] = [Backend::Vulkan, Backend::Gl];

impl Backend {
    /// The name the setting (`SUSANOO_GPU_BACKEND`) uses.
    pub fn name(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::Gl => "gles",
        }
    }

    /// The API's name, as the start-up log line spells it.
    pub fn api(self) -> &'static str {
        match self {
            Self::Vulkan => "Vulkan",
            Self::Gl => "OpenGL ES",
        }
    }

    /// What `wgpu` is asked for.
    fn backends(self) -> wgpu::Backends {
        match self {
            Self::Vulkan => wgpu::Backends::VULKAN,
            Self::Gl => wgpu::Backends::GL,
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "vulkan" | "vk" => Some(Self::Vulkan),
            "gl" | "gles" | "opengl" | "opengl-es" => Some(Self::Gl),
            _ => None,
        }
    }
}

/// The backend order a run with `value` set tries.
///
/// - `None`, an empty value or `auto`: [`DEFAULT_ORDER`] — Vulkan, then
///   OpenGL ES;
/// - one name (`vulkan`, `gl`/`gles`/`opengl`): only that API, so a forced
///   backend is never quietly replaced by the other one;
/// - a comma-separated list (`gl,vulkan`): exactly that order, first one that
///   can draw winning. A repeated name is kept once.
///
/// An unknown name is an error, which the caller logs before using
/// [`DEFAULT_ORDER`]: a typo must not leave the app without a device.
pub fn parse_preference(value: Option<&str>) -> Result<Vec<Backend>, String> {
    let Some(value) = value.map(str::trim) else {
        return Ok(DEFAULT_ORDER.to_vec());
    };
    if value.is_empty() || value.eq_ignore_ascii_case("auto") {
        return Ok(DEFAULT_ORDER.to_vec());
    }
    let mut order = Vec::new();
    for name in value.split(',') {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let backend = Backend::from_name(name)
            .ok_or_else(|| format!("unknown GPU backend `{name}` (use vulkan, gl or auto)"))?;
        if !order.contains(&backend) {
            order.push(backend);
        }
    }
    if order.is_empty() {
        return Ok(DEFAULT_ORDER.to_vec());
    }
    Ok(order)
}

/// The order [`Gpu::new`] uses: `SUSANOO_GPU_BACKEND`, else [`DEFAULT_ORDER`].
fn order_from_env() -> Vec<Backend> {
    match parse_preference(std::env::var("SUSANOO_GPU_BACKEND").ok().as_deref()) {
        Ok(order) => order,
        Err(error) => {
            report(&format!("gpu: {error}; using the default order"));
            DEFAULT_ORDER.to_vec()
        }
    }
}

/// Why there is no device.
#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    /// No adapter at all for this backend.
    #[error("no GPU adapter: {0}")]
    NoAdapter(String),
    /// An adapter was found but the device could not be created.
    #[error("no GPU device: {0}")]
    NoDevice(String),
    /// The adapter cannot present on the window: no format, present mode or
    /// alpha mode the two of them agree on.
    #[error("no presentable surface: {0}")]
    NoSurface(String),
    /// Every backend in the run's order failed; one reason per backend.
    #[error("no backend can draw: {0}")]
    NoBackend(String),
}

/// What we got, for the log line at start-up.
#[derive(Debug, Clone)]
pub struct GpuInfo {
    /// `Vulkan`, or `OpenGL ES` when the run fell back.
    pub backend: String,
    /// The adapter's name, e.g. "PowerVR D-Series DXT-48-1536".
    pub adapter: String,
    /// `discrete`, `integrated`, `virtual`, `cpu` or `other`.
    pub device_type: String,
    /// The API version the adapter reports, as `wgpu` words it.
    pub version: String,
}

impl GpuInfo {
    /// One line for the log.
    pub fn summary(&self) -> String {
        format!(
            "gpu: {} via {} ({}, {})",
            self.adapter, self.backend, self.device_type, self.version
        )
    }
}

/// A device to draw with.
///
/// Shared through `Arc` because the surface and the quad renderer
/// renderer all need the same device and queue.
pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: Arc<wgpu::Device>,
    pub queue: Arc<wgpu::Queue>,
    pub info: GpuInfo,
    /// The API this device, its adapter and its surfaces belong to.
    pub backend: Backend,
    /// The quad shader's uniform block (target size).
    pub(crate) quad_layout: wgpu::BindGroupLayout,
    /// The texture + sampler pair every quad draws with.
    pub(crate) texture_layout: wgpu::BindGroupLayout,
    /// Nearest and linear, created once (no backend lets a bind group hold a
    /// sampler it was not made with).
    samplers: [wgpu::Sampler; 2],
    /// Kept alive: dropping it invalidates the adapters it produced, and
    /// surfaces are created from it.
    instance: wgpu::Instance,
}

/// The first presentable format we prefer: an 8-bit sRGB or plain RGBA target
/// keeps the engine's 8-bit maths, and no HDR is involved.
pub const PREFERRED_FORMATS: [wgpu::TextureFormat; 3] = [
    wgpu::TextureFormat::Bgra8Unorm,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba8UnormSrgb,
];

impl Gpu {
    /// A device for drawing offscreen (the tests, the examples): the run's
    /// order from `SUSANOO_GPU_BACKEND`, Vulkan first.
    pub fn new() -> Result<Self, GpuError> {
        Self::offscreen(&order_from_env())
    }

    /// A device for drawing offscreen, trying `order` and nothing else.
    pub fn offscreen(order: &[Backend]) -> Result<Self, GpuError> {
        Self::open(order, |_| Ok(None))
    }

    /// A device that can present on `window`, trying `order` in turn.
    ///
    /// A backend is only taken when it gives both a device *and* a usable
    /// surface for this window: `wgpu` reports adapters that the window's
    /// compositor cannot present with, and a device that cannot make a
    /// swapchain draws nothing. That is what makes the fallback real — a
    /// Vulkan adapter that exists but refuses the window moves the run to
    /// OpenGL ES, instead of a black screen.
    pub fn for_window<W>(
        order: &[Backend],
        window: W,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError>
    where
        W: Clone + Into<wgpu::SurfaceTarget<'static>>,
    {
        let (width, height) = (width.max(1), height.max(1));
        Self::open(order, move |instance| {
            let surface = instance
                .create_surface(window.clone())
                .map_err(|error| GpuError::NoSurface(error.to_string()))?;
            Ok(Some((surface, width, height)))
        })
    }

    /// A device that can present on an `ANativeWindow` (an Android
    /// `Presentation`'s surface), trying `order` in turn.
    ///
    /// The window is borrowed: the caller keeps its platform reference alive
    /// for as long as any surface made from it lives.
    #[cfg(target_os = "android")]
    #[allow(unsafe_code)]
    pub fn for_android_window(
        order: &[Backend],
        window: crate::AndroidWindow,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError> {
        let (width, height) = (width.max(1), height.max(1));
        Self::open(order, move |instance| {
            // SAFETY: the caller guarantees the window outlives the surface.
            let surface = unsafe { instance.create_surface_unsafe(window.target()) }
                .map_err(|error| GpuError::NoSurface(error.to_string()))?;
            Ok(Some((surface, width, height)))
        })
    }

    /// A device that can present on whatever `target` builds, trying `order` in
    /// turn.
    ///
    /// `for_window` takes something `Clone`; this takes a factory instead, for
    /// a target that cannot be cloned — an `ANativeWindow` from a Java
    /// `Surface`, which is a bare pointer wrapped for `wgpu`'s
    /// `SurfaceTarget`. A fresh target is built per attempt because a surface
    /// belongs to one instance and an instance to one backend.
    pub fn for_target<F>(
        order: &[Backend],
        mut target: F,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError>
    where
        F: FnMut() -> wgpu::SurfaceTarget<'static>,
    {
        let (width, height) = (width.max(1), height.max(1));
        Self::open(order, move |instance| {
            let surface = instance
                .create_surface(target())
                .map_err(|error| GpuError::NoSurface(error.to_string()))?;
            Ok(Some((surface, width, height)))
        })
    }

    /// The backend order's first success, with a fresh surface for the window
    /// (if any) per attempt: a surface belongs to one instance, and an
    /// instance to one backend.
    fn open<F>(order: &[Backend], mut present: F) -> Result<Self, GpuError>
    where
        F: FnMut(&wgpu::Instance) -> Result<Option<(wgpu::Surface<'static>, u32, u32)>, GpuError>,
    {
        first_working(order, |backend| Self::attempt(backend, &mut present)).map(|(_, gpu)| gpu)
    }

    /// One backend: its instance, its adapters in rank order, and for each of
    /// them a device, plus a configured surface when a window is involved.
    fn attempt<F>(backend: Backend, present: &mut F) -> Result<Self, GpuError>
    where
        F: FnMut(&wgpu::Instance) -> Result<Option<(wgpu::Surface<'static>, u32, u32)>, GpuError>,
    {
        /* The flags come from the environment when it names them
         * (`WGPU_VALIDATION=0` turns the Vulkan validation layer off, which a
         * CI machine without a working layer wants), and from the build
         * configuration otherwise. */
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: backend.backends(),
            ..wgpu::InstanceDescriptor::new_without_display_handle_from_env()
        });
        let adapters = pollster::block_on(instance.enumerate_adapters(backend.backends()));
        // Take the first usable adapter in the order `wgpu` reports them, but
        // prefer a hardware device over a software one.
        let mut candidates: Vec<_> = adapters
            .into_iter()
            .filter(|adapter| adapter.get_info().device_type != wgpu::DeviceType::Other)
            .collect();
        candidates.sort_by_key(|adapter| rank(adapter.get_info().device_type));
        if candidates.is_empty() {
            return Err(GpuError::NoAdapter(format!(
                "no {} adapter",
                backend.name()
            )));
        }

        let mut last = GpuError::NoAdapter(format!("no {} adapter", backend.name()));
        for adapter in candidates {
            let info = adapter.get_info();
            // A surface must be presentable with *this* adapter before its
            // device is worth making: `get_capabilities` reports nothing when
            // the adapter and the window's compositor do not match.
            let presented = match present(&instance) {
                Ok(Some((surface, width, height))) => {
                    let capabilities = surface.get_capabilities(&adapter);
                    if WindowSurface::configure_for(&capabilities, width, height).is_none() {
                        last = GpuError::NoSurface(format!(
                            "{} has no usable surface configuration",
                            info.name
                        ));
                        continue;
                    }
                    Some((surface, width, height))
                }
                Ok(None) => None,
                // The window itself is unusable for this backend; the next one
                // may still have a surface for it.
                Err(error) => return Err(error),
            };
            match Self::build(backend, instance.clone(), adapter) {
                Ok(gpu) => {
                    // The configuration is only believed once the swapchain it
                    // describes exists; that, not the capability list, is what
                    // the first frame draws into.
                    if let Some((surface, width, height)) = presented
                        && let Err(error) =
                            WindowSurface::from_surface(&gpu, surface, width, height)
                    {
                        last = GpuError::NoSurface(format!("{}: {error}", info.name));
                        continue;
                    }
                    return Ok(gpu);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// The device, its layouts and its samplers, from an adapter this backend
    /// produced.
    fn build(
        backend: Backend,
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
    ) -> Result<Self, GpuError> {
        let info = adapter.get_info();
        let required = adapter.limits();
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("susanoo"),
            // RGSS draws with 8-bit textures and no storage buffers, so
            // the adapter's own limits are plenty; ask for them and fail
            // loudly rather than silently dropping features.
            required_features: wgpu::Features::empty(),
            required_limits: required,
            ..Default::default()
        };
        let request = adapter.request_device(&descriptor);
        let (device, queue) = match pollster::block_on(request) {
            Ok((device, queue)) => (device, queue),
            Err(error) => return Err(GpuError::NoDevice(format!("{}: {error}", info.name))),
        };
        let gpu_info = GpuInfo {
            backend: backend.api().to_string(),
            adapter: info.name.clone(),
            device_type: device_type(info.device_type),
            version: info.driver_info.clone(),
        };
        let device = Arc::new(device);
        let quad_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("susanoo quad uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("susanoo texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let samplers = [Filter::Nearest, Filter::Linear].map(|filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("susanoo sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: match filter {
                    Filter::Nearest => wgpu::FilterMode::Nearest,
                    Filter::Linear => wgpu::FilterMode::Linear,
                },
                min_filter: match filter {
                    Filter::Nearest => wgpu::FilterMode::Nearest,
                    Filter::Linear => wgpu::FilterMode::Linear,
                },
                mipmap_filter: wgpu::MipmapFilterMode::Nearest,
                ..Default::default()
            })
        });
        device.on_uncaptured_error(Arc::new(|error| {
            // A GPU error must never take the game down silently.
            crate::gpu::report(&format!("gpu: uncaptured error: {error}"));
        }));
        Ok(Self {
            adapter,
            device,
            queue: Arc::new(queue),
            info: gpu_info,
            backend,
            quad_layout,
            texture_layout,
            samplers,
            instance,
        })
    }

    /// A drawing surface for a window handle. The surface borrows nothing, so
    /// the window may be owned by the caller (`wgpu` keeps its handle; the
    /// window must outlive the surface).
    pub fn create_surface<W>(
        &self,
        window: W,
    ) -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError>
    where
        W: Into<wgpu::SurfaceTarget<'static>>,
    {
        self.instance.create_surface(window)
    }

    /// A drawing surface for an Android `ANativeWindow`.
    #[cfg(target_os = "android")]
    #[allow(unsafe_code)]
    pub(crate) fn create_surface_unsafe(
        &self,
        window: crate::AndroidWindow,
    ) -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError> {
        // SAFETY: the caller guarantees the window outlives the surface.
        unsafe { self.instance.create_surface_unsafe(window.target()) }
    }

    /// The sampler for a filter mode.
    pub fn sampler(&self, filter: Filter) -> &wgpu::Sampler {
        match filter {
            Filter::Nearest => &self.samplers[0],
            Filter::Linear => &self.samplers[1],
        }
    }
}

/// Runs `attempt` over `order` and returns the first success.
///
/// The first backend that cannot give a device, or a surface for the window,
/// is reported and the next one is tried; a one-entry `order` therefore never
/// falls back, which is how a forced backend is checked.
fn first_working<T>(
    order: &[Backend],
    mut attempt: impl FnMut(Backend) -> Result<T, GpuError>,
) -> Result<(Backend, T), GpuError> {
    let mut reasons: Vec<String> = Vec::new();
    for (index, backend) in order.iter().enumerate() {
        match attempt(*backend) {
            Ok(value) => {
                if index > 0 {
                    report(&format!(
                        "gpu: drawing on {} after {} could not",
                        backend.api(),
                        order[index - 1].name()
                    ));
                }
                return Ok((*backend, value));
            }
            Err(error) => {
                let more = index + 1 < order.len();
                report(&format!(
                    "gpu: {} cannot draw: {error}{}",
                    backend.name(),
                    if more { "; trying the fallback" } else { "" }
                ));
                reasons.push(format!("{}: {error}", backend.name()));
            }
        }
    }
    Err(GpuError::NoBackend(reasons.join("; ")))
}

/// How a device ranks against the others of its backend: hardware first, a
/// software device last.
fn rank(kind: wgpu::DeviceType) -> u8 {
    match kind {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    }
}

/// The swapchain format to use, from what a surface reports.
///
/// The first of [`PREFERRED_FORMATS`] the surface offers, else whatever it
/// offers first: a compositor that only knows a 10-bit format still gets a
/// window instead of a refusal.
pub fn pick_format(capabilities: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat {
    PREFERRED_FORMATS
        .iter()
        .copied()
        .find(|format| capabilities.formats.contains(format))
        .or_else(|| capabilities.formats.first().copied())
        .unwrap_or(wgpu::TextureFormat::Bgra8Unorm)
}

fn device_type(kind: wgpu::DeviceType) -> String {
    match kind {
        wgpu::DeviceType::DiscreteGpu => "discrete".into(),
        wgpu::DeviceType::IntegratedGpu => "integrated".into(),
        wgpu::DeviceType::VirtualGpu => "virtual".into(),
        wgpu::DeviceType::Cpu => "cpu".into(),
        wgpu::DeviceType::Other => "other".into(),
    }
}

/// Where GPU errors go. `wgpu` calls this from its own threads, so it must not
/// touch anything that is not shared. The application installs a printer
/// (its log); without one the error goes to stderr.
/// Where GPU errors go: the application's log, or stderr.
type Reporter = Arc<dyn Fn(&str) + Send + Sync>;

static REPORTER: std::sync::OnceLock<Reporter> = std::sync::OnceLock::new();

/// Routes GPU errors to `printer` (the application's log).
pub fn set_reporter(printer: Reporter) {
    let _ = REPORTER.set(printer);
}

pub(crate) fn report(message: &str) {
    match REPORTER.get() {
        Some(printer) => printer(message),
        None => eprintln!("{message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_order_is_vulkan_first() {
        assert_eq!(
            parse_preference(None).unwrap(),
            vec![Backend::Vulkan, Backend::Gl]
        );
        assert_eq!(parse_preference(Some("")).unwrap(), DEFAULT_ORDER.to_vec());
        assert_eq!(
            parse_preference(Some("auto")).unwrap(),
            DEFAULT_ORDER.to_vec()
        );
        assert_eq!(DEFAULT_ORDER[0], Backend::Vulkan);
    }

    #[test]
    fn one_name_forces_that_backend_and_nothing_else() {
        assert_eq!(
            parse_preference(Some("vulkan")).unwrap(),
            vec![Backend::Vulkan]
        );
        assert_eq!(parse_preference(Some(" gl ")).unwrap(), vec![Backend::Gl]);
        assert_eq!(parse_preference(Some("GLES")).unwrap(), vec![Backend::Gl]);
        assert_eq!(parse_preference(Some("opengl")).unwrap(), vec![Backend::Gl]);
    }

    #[test]
    fn a_list_is_tried_in_the_order_given() {
        assert_eq!(
            parse_preference(Some("gl,vulkan")).unwrap(),
            vec![Backend::Gl, Backend::Vulkan]
        );
        // A repeated name is kept once: the backends are a list, not a set of
        // attempts.
        assert_eq!(
            parse_preference(Some("vulkan, gl ,vulkan")).unwrap(),
            vec![Backend::Vulkan, Backend::Gl]
        );
    }

    #[test]
    fn an_unknown_backend_is_an_error() {
        let error = parse_preference(Some("vulkan,voodoo")).unwrap_err();
        assert!(error.contains("voodoo"), "{error}");
    }

    #[test]
    fn the_first_backend_that_can_draw_wins() {
        let mut tried = Vec::new();
        let picked = first_working(&DEFAULT_ORDER, |backend| {
            tried.push(backend);
            match backend {
                Backend::Vulkan => Err(GpuError::NoDevice("out of memory".into())),
                Backend::Gl => Ok(backend),
            }
        })
        .unwrap();
        assert_eq!(picked.0, Backend::Gl);
        assert_eq!(tried, vec![Backend::Vulkan, Backend::Gl]);
    }

    #[test]
    fn a_vulkan_device_without_a_presentable_surface_falls_back() {
        let mut tried = Vec::new();
        let picked = first_working(&DEFAULT_ORDER, |backend| {
            tried.push(backend);
            match backend {
                Backend::Vulkan => Err(GpuError::NoSurface(
                    "no usable surface configuration".into(),
                )),
                Backend::Gl => Ok(backend),
            }
        })
        .unwrap();
        assert_eq!(picked.0, Backend::Gl);
        assert_eq!(tried, vec![Backend::Vulkan, Backend::Gl]);
    }

    #[test]
    fn a_forced_backend_does_not_fall_back() {
        let mut tried = Vec::new();
        let forced = parse_preference(Some("vulkan")).unwrap();
        let error = first_working(&forced, |backend| {
            tried.push(backend);
            Err::<Backend, _>(GpuError::NoAdapter("no adapter".into()))
        })
        .unwrap_err();
        assert_eq!(tried, vec![Backend::Vulkan]);
        // The reason names the backend that was asked for and never pretends
        // the other one was tried.
        let message = error.to_string();
        assert!(message.contains("vulkan: no GPU adapter"), "{message}");
        assert!(!message.contains("gles"), "{message}");
    }

    #[test]
    fn every_reason_is_reported_when_no_backend_can_draw() {
        let error = first_working(&DEFAULT_ORDER, |backend| match backend {
            Backend::Vulkan => Err::<Backend, _>(GpuError::NoAdapter("no adapter".into())),
            Backend::Gl => Err(GpuError::NoSurface("no configuration".into())),
        })
        .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("vulkan: no GPU adapter"), "{message}");
        assert!(
            message.contains("gles: no presentable surface"),
            "{message}"
        );
    }

    #[test]
    fn a_hardware_adapter_ranks_before_a_software_one() {
        assert!(rank(wgpu::DeviceType::DiscreteGpu) < rank(wgpu::DeviceType::IntegratedGpu));
        assert!(rank(wgpu::DeviceType::IntegratedGpu) < rank(wgpu::DeviceType::VirtualGpu));
        assert!(rank(wgpu::DeviceType::VirtualGpu) < rank(wgpu::DeviceType::Cpu));
    }

    #[test]
    fn the_api_names_are_what_the_log_prints() {
        assert_eq!(Backend::Vulkan.api(), "Vulkan");
        assert_eq!(Backend::Gl.api(), "OpenGL ES");
        assert_eq!(Backend::Gl.name(), "gles");
    }
}
