use std::{error::Error, sync::Arc};

use ignit_core::wgpu_util::block_on;
use log::{debug, info, warn};
use wgpu::{
    Adapter, BackendOptions, Backends, CompositeAlphaMode, CreateSurfaceError,
    CurrentSurfaceTexture, Device, DeviceDescriptor, ExperimentalFeatures, Features, Instance,
    InstanceDescriptor, InstanceFlags, Limits, MemoryBudgetThresholds, MemoryHints,
    PowerPreference, PresentMode, Queue, QueueDescriptor, RequestAdapterError,
    RequestAdapterOptions, RequestDeviceError, Surface, SurfaceCapabilities, SurfaceColorSpace,
    SurfaceConfiguration, TextureFormat, TextureUsages, Trace,
};
use winit::{
    dpi::Size,
    error::OsError,
    event_loop::{ActiveEventLoop, OwnedDisplayHandle},
    window::{Fullscreen, Window},
};

use crate::AppSettings;

/// Alias for [`AppContext`].
pub type AppCtx = AppContext;

/// Owned window and WGPU context for a running application.
///
/// Creates the winit window, WGPU instance, surface, adapter, device, and
/// queue, and configures the surface from [`AppSettings`]. Uncaptured WGPU
/// errors are routed through the crate's error journal, as installed by
/// [`AppContext::new`].
#[derive(Debug)]
pub struct AppContext {
    /// Shared with the surface, which keeps the native window alive for as
    /// long as the surface exists.
    window: Arc<Window>,
    instance: Instance,
    adapter: Adapter,
    device: Device,
    queue: Queue,
    /// The GPU surface. `None` while the app is suspended on Android (the
    /// native window was destroyed) and recreated on resume.
    surface: Option<Surface<'static>>,
}

impl AppContext {
    /// Creates the window and initializes the WGPU context for it.
    ///
    /// Requests the high-performance adapter, enables supported optional
    /// device features, configures the surface for VSync and the requested
    /// present mode, and installs the uncaptured-error logger.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use ignit_app::{AppContext, AppSettings};
    /// use winit::event_loop::ActiveEventLoop;
    ///
    /// fn create(event_loop: &ActiveEventLoop) -> Result<AppContext, Box<dyn std::error::Error>> {
    ///     AppContext::new(event_loop, &AppSettings::default())
    /// }
    /// ```
    pub fn new(
        event_loop: &ActiveEventLoop,
        settings: &AppSettings,
    ) -> Result<Self, Box<dyn Error>> {
        let window = Arc::new(Self::make_window(
            event_loop,
            settings.size,
            &settings.name,
            settings.fullscreen,
        )?);
        debug!("Window: {:?}", window);

        let owned_display_handle = event_loop.owned_display_handle();
        let instance = Self::make_instance(owned_display_handle);
        debug!("Instance: {:?}", instance);

        // `create_surface` takes ownership of the window handle inside the
        // surface. Passing a cloned `Arc<Window>` therefore produces a
        // genuinely `'static` surface without a self-referential lifetime or
        // an unsafe lifetime extension.
        let surface = Self::make_surface(&instance, Arc::clone(&window))?;
        debug!("Surface: {:?}", surface);

        let adapter = Self::make_adapter(&instance, &surface)?;
        debug!("Adapter: {:?}", adapter);

        let adapter_info = adapter.get_info();
        log::info!("[ignit] Selected adapter: {}", adapter_info.name);
        log::info!("[ignit]   backend:    {:?}", adapter_info.backend);
        log::info!("[ignit]   device type: {:?}", adapter_info.device_type);
        log::info!("[ignit]   vendor ID:  0x{:04X}", adapter_info.vendor);
        log::info!("[ignit]   device ID:  0x{:04X}", adapter_info.device);

        log::info!("[ignit] All available adapters:");
        let all_adapters = block_on(instance.enumerate_adapters(Backends::all()));
        for adapter in all_adapters {
            let info = adapter.get_info();
            log::info!(
                "[ignit]   - {} (backend: {:?}, type: {:?})",
                info.name,
                info.backend,
                info.device_type,
            );
        }

        let (device, queue) = Self::make_device_and_queue(&adapter)?;
        debug!("Device: {:?}", device);
        debug!("Queue: {:?}", queue);

        // Surface wgpu errors through the `log` crate so they appear in logcat
        // (`rust_std_out` tag) instead of a panic whose output gets filtered.
        // The journal logs the first occurrence in full and rate-limits repeats.
        device.on_uncaptured_error(Arc::new(|err| {
            crate::gpu_errors::record_uncaptured(&err);
        }));

        let ctx = Self {
            window,
            instance,
            adapter,
            device,
            queue,
            surface: Some(surface),
        };

        let surface_configuration =
            ctx.make_surface_configuration(settings.vsync_enabled, settings.present_mode);
        ctx.reconfigure_surface(&surface_configuration);

        Ok(ctx)
    }

    fn make_window<S: Into<String>>(
        event_loop: &ActiveEventLoop,
        inner_size: Size,
        title: S,
        fullscreen: bool,
    ) -> Result<Window, OsError> {
        let attributes = Window::default_attributes()
            .with_active(true)
            .with_inner_size(inner_size)
            .with_title(title);
        let attributes = if fullscreen && !cfg!(any(target_os = "android", target_os = "ios")) {
            attributes.with_fullscreen(Some(Self::fullscreen_mode(event_loop)))
        } else {
            attributes
        };
        event_loop.create_window(attributes)
    }

    /// Picks an exclusive video mode at the monitor's current resolution with
    /// the highest refresh rate. Falls back to borderless fullscreen when the
    /// platform exposes no exclusive modes.
    fn fullscreen_mode(event_loop: &ActiveEventLoop) -> Fullscreen {
        // Wayland ignores exclusive fullscreen requests, so use borderless
        // there instead of silently leaving the window non-fullscreen.
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Fullscreen::Borderless(None);
        }

        let Some(monitor) = event_loop.primary_monitor() else {
            return Fullscreen::Borderless(None);
        };

        let desktop_size = monitor.size();
        let modes = monitor.video_modes().collect::<Vec<_>>();
        let mode = modes
            .iter()
            .filter(|mode| mode.size() == desktop_size)
            .max_by_key(|mode| mode.refresh_rate_millihertz())
            .or_else(|| {
                modes.iter().max_by_key(|mode| {
                    (
                        mode.size().width,
                        mode.size().height,
                        mode.refresh_rate_millihertz(),
                    )
                })
            })
            .cloned();

        match mode {
            Some(mode) => Fullscreen::Exclusive(mode),
            None => Fullscreen::Borderless(None),
        }
    }

    fn make_instance(owned_display_handle: OwnedDisplayHandle) -> Instance {
        #[cfg(target_os = "windows")]
        unsafe {
            // VK_LAYER_AMD_switchable_graphics hangs vkEnumeratePhysicalDevices
            // on some AMD driver versions. Disable the implicit layer.
            std::env::set_var("DISABLE_LAYER_AMD_SWITCHABLE_GRAPHICS_1", "1");
        }

        Instance::new(InstanceDescriptor {
            backends: Backends::from_env().unwrap_or(Backends::all()),
            flags: InstanceFlags::from_build_config(),
            backend_options: BackendOptions::from_env_or_default(),
            memory_budget_thresholds: MemoryBudgetThresholds::default(),
            display: Some(Box::new(owned_display_handle)),
        })
    }

    fn make_surface(
        instance: &Instance,
        window: Arc<Window>,
    ) -> Result<Surface<'static>, CreateSurfaceError> {
        instance.create_surface(window)
    }

    fn make_adapter(
        instance: &Instance,
        surface: &Surface,
    ) -> Result<Adapter, RequestAdapterError> {
        let adapter = block_on(instance.request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(surface),
            apply_limit_buckets: false,
        }));

        if let Err(error) = &adapter {
            let available = block_on(instance.enumerate_adapters(Backends::all()));
            log::error!(
                "Failed to request a GPU adapter ({error:?}); {} adapter(s) are available. \
                 macOS and iOS render through Metal; virtual machines without GPU acceleration \
                 cannot present a frame.",
                available.len()
            );
        }

        adapter
    }

    fn make_device_and_queue(adapter: &Adapter) -> Result<(Device, Queue), RequestDeviceError> {
        // Only request features the adapter actually reports. In particular
        // `POLYGON_MODE_LINE` is commonly missing on mobile GPUs (Android), and
        // requesting unsupported features makes `request_device` fail outright.
        let mut features = Features::default();
        for feature in [
            Features::POLYGON_MODE_LINE,
            Features::TIMESTAMP_QUERY,
            Features::TIMESTAMP_QUERY_INSIDE_ENCODERS,
            Features::RG11B10UFLOAT_RENDERABLE,
            Features::TEXTURE_COMPRESSION_BC,
        ] {
            if adapter.features().contains(feature) {
                features |= feature;
            }
        }

        if !adapter
            .features()
            .contains(Features::TEXTURE_COMPRESSION_BC)
        {
            log::info!(
                "[ignit] BC texture compression is unavailable on this adapter; \
                 DDS textures fall back to a 1x1 placeholder"
            );
        }

        block_on(adapter.request_device(&DeviceDescriptor {
            label: Some("Ignit GPU"),
            required_features: features,
            required_limits: Limits::default(),
            default_queue: QueueDescriptor {
                label: Some("Ignit GPU Queue"),
            },
            memory_hints: MemoryHints::Performance,
            trace: Trace::Off,
            experimental_features: ExperimentalFeatures::disabled(),
        }))
    }

    fn make_view_formats(
        capabilities: &SurfaceCapabilities,
    ) -> (TextureFormat, Vec<TextureFormat>) {
        let first_format = capabilities
            .formats
            .first()
            .expect("There must be at least one surface format!");
        let srgb_format = first_format.add_srgb_suffix();

        let base = srgb_format.remove_srgb_suffix();
        let view_formats: Vec<TextureFormat> = capabilities
            .formats
            .iter()
            .filter(|f| f.remove_srgb_suffix() == base)
            .copied()
            .collect();

        (srgb_format, view_formats)
    }

    /// Returns the optional features supported by the selected adapter.
    pub fn adapter_features(&self) -> wgpu::Features {
        self.adapter.features()
    }

    /// Returns the configured format of the surface.
    ///
    /// Panics when the app is suspended and the surface has been dropped, or
    /// when the surface has not been configured yet.
    pub fn get_first_view_format(&self) -> TextureFormat {
        self.surface
            .as_ref()
            .expect("Surface must be present (app not suspended)!")
            .get_configuration()
            .expect("Surface must be configured first!")
            .format
    }

    /// Builds a surface configuration for the current window size.
    ///
    /// Uses `requested_present_mode` when the surface advertises it, otherwise
    /// falls back to `AutoVsync` or `AutoNoVsync` according to `vsync`.
    /// Configures an sRGB format, render-attachment usage, and view formats
    /// when the adapter supports surface view formats.
    pub fn make_surface_configuration(
        &self,
        vsync: bool,
        requested_present_mode: Option<PresentMode>,
    ) -> SurfaceConfiguration {
        let surface = self
            .surface
            .as_ref()
            .expect("Surface must be present (app not suspended)!");
        let capabilities = surface.get_capabilities(&self.adapter);

        let fallback = match vsync {
            true => PresentMode::AutoVsync,
            // Note: `Auto*` modes gracefully fall back to a supported mode
            // inside wgpu (AutoNoVsync -> Immediate -> Mailbox -> Fifo),
            // while bare `Immediate`/`Mailbox`/`FifoRelaxed` fail validation
            // on surfaces that don't advertise them (e.g. Android).
            false => PresentMode::AutoNoVsync,
        };
        let present_mode = match requested_present_mode {
            Some(mode) if capabilities.present_modes.contains(&mode) => mode,
            Some(mode) => {
                warn!(
                    "[Surface] Requested present mode {mode:?} is unsupported; using {fallback:?}"
                );
                fallback
            }
            None => fallback,
        };

        info!(
            "[Surface] Supported present modes: {:?}, selected: {:?} (vsync={})",
            capabilities.present_modes, present_mode, vsync
        );

        let window_size = self.window.inner_size();

        let (srgb_format, view_formats) = Self::make_view_formats(&capabilities);

        // Some adapters (e.g. the Android emulator's Vulkan backend) do not
        // support `SURFACE_VIEW_FORMATS`; configuring a surface with a
        // non-empty `view_formats` list fails with `MissingDownlevelFlags`.
        // Only request them when the adapter supports the flag.
        let supports_view_formats = self
            .adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
        if !supports_view_formats {
            warn!(
                "[Surface] SURFACE_VIEW_FORMATS not supported; configuring surface without view_formats"
            );
        }

        let mut default_config = surface
            .get_default_config(&self.adapter, window_size.width, window_size.height)
            .unwrap_or(SurfaceConfiguration {
                usage: TextureUsages::empty(),
                format: TextureFormat::Rgba8UnormSrgb,
                width: 100,
                height: 100,
                present_mode,
                desired_maximum_frame_latency: 2,
                alpha_mode: CompositeAlphaMode::Auto,
                view_formats: vec![],
                color_space: SurfaceColorSpace::Auto,
            });

        default_config.present_mode = present_mode;
        default_config.alpha_mode = CompositeAlphaMode::Auto;
        default_config.format = srgb_format;
        default_config.usage = TextureUsages::RENDER_ATTACHMENT;
        default_config.view_formats = if supports_view_formats {
            view_formats
        } else {
            vec![]
        };
        default_config.width = window_size.width;
        default_config.height = window_size.height;
        default_config.desired_maximum_frame_latency = 2;

        default_config
    }

    /// Acquires the next swapchain texture from the surface.
    pub fn current_surface_texture(&self) -> CurrentSurfaceTexture {
        self.surface().get_current_texture()
    }

    /// Applies a surface configuration to the swapchain.
    pub fn reconfigure_surface(&self, configuration: &SurfaceConfiguration) {
        let surface = self
            .surface
            .as_ref()
            .expect("Surface must be present (app not suspended)!");
        surface.configure(&self.device, configuration);
    }

    /// Drops the GPU surface. Called on suspend on Android, where the native
    /// window is destroyed; the surface must be recreated on resume.
    pub fn drop_surface(&mut self) {
        self.surface = None;
    }

    /// Recreates the GPU surface from the current (recreated) native window,
    /// reconfigures it, and returns the resulting surface configuration.
    /// Called on resume after [`AppContext::drop_surface`].
    pub fn recreate_surface(
        &mut self,
        vsync: bool,
        requested_present_mode: Option<PresentMode>,
    ) -> SurfaceConfiguration {
        let surface = Self::make_surface(&self.instance, Arc::clone(&self.window))
            .expect("Failed to recreate surface on resume");
        self.surface = Some(surface);
        let config = self.make_surface_configuration(vsync, requested_present_mode);
        self.reconfigure_surface(&config);
        config
    }

    /// Returns the WGPU instance.
    pub fn instance(&self) -> &Instance {
        &self.instance
    }

    /// Returns the WGPU instance mutably.
    pub fn instance_mut(&mut self) -> &mut Instance {
        &mut self.instance
    }

    /// Returns the selected GPU adapter.
    pub fn adapter(&self) -> &Adapter {
        &self.adapter
    }

    /// Returns the selected GPU adapter mutably.
    pub fn adapter_mut(&mut self) -> &mut Adapter {
        &mut self.adapter
    }

    /// Returns the WGPU device.
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// Returns the WGPU device mutably.
    pub fn device_mut(&mut self) -> &mut Device {
        &mut self.device
    }

    /// Returns the WGPU queue.
    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    /// Returns the WGPU queue mutably.
    pub fn queue_mut(&mut self) -> &mut Queue {
        &mut self.queue
    }

    /// Returns the GPU surface.
    ///
    /// Panics when the app is suspended and the surface has been dropped.
    pub fn surface(&self) -> &Surface<'static> {
        self.surface
            .as_ref()
            .expect("Surface must be present (app not suspended)!")
    }

    /// Returns the GPU surface mutably.
    ///
    /// Panics when the app is suspended and the surface has been dropped.
    pub fn surface_mut(&mut self) -> &mut Surface<'static> {
        self.surface
            .as_mut()
            .expect("Surface must be present (app not suspended)!")
    }

    /// Returns the native window backing the surface.
    pub fn window(&self) -> &Window {
        &self.window
    }
}
