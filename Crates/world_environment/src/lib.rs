//! HDR environments and image-based lighting for Ignit.
//!
//! [`WorldEnvironment`] turns a [`WorldEnvironmentDescriptor`] — an HDR file,
//! raw equirectangular bytes, an analytic generated sky, or
//! [`WorldEnvironmentDescriptor::None`] — into GPU textures for diffuse
//! irradiance and specular reflections, together with the skybox material
//! shader.
//!
//! Construct the environment once with [`WorldEnvironment::from_descriptor`]
//! and store it as an ECS resource (`world.insert_resource(...)`); there is
//! typically only one active environment. Generated dynamic skies can be
//! animated cheaply in place with [`WorldEnvironment::update_sky_parameters`]
//! after checking [`WorldEnvironment::can_update_dynamic_sky`].
//!
//! Pure description and sky-math types work without a GPU:
//!
//! ```
//! use ignit_world_environment::{
//!     GeneratedSkyParameters, SunPosition, WorldEnvironmentDescriptor,
//! };
//!
//! let params = GeneratedSkyParameters {
//!     sun_position: SunPosition::TimeOfDay { hours: 12.0 },
//!     ..GeneratedSkyParameters::default()
//! };
//! let sun = params.sun_direction();
//! assert!(sun[1] > 0.99);
//!
//! let descriptor = WorldEnvironmentDescriptor::Generated {
//!     cube_face_size: WorldEnvironmentDescriptor::DEFAULT_SIZE,
//!     sampling_type: WorldEnvironmentDescriptor::DEFAULT_SAMPLING_TYPE,
//!     custom_specular_mip_level_count: None,
//!     parameters: Some(params),
//!     dynamic: false,
//! };
//! assert!(matches!(descriptor, WorldEnvironmentDescriptor::Generated { .. }));
//! ```
//!
//! GPU generation requires a `wgpu` device and queue; examples that create
//! environments or textures are marked `no_run`.

use cgmath::Vector2;
use ignit_file_manager::FileManager;
use image::{GenericImageView, ImageReader};
use log::{debug, info, warn};
use std::error::Error;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use wgpu::MipmapFilterMode;
use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout,
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource, BindingType,
    BufferBindingType, BufferUsages, CommandEncoder, CompareFunction, ComputePassDescriptor,
    ComputePipeline, ComputePipelineDescriptor, Device, Extent3d, FilterMode as WFilterMode,
    PipelineLayoutDescriptor, Queue, SamplerBindingType, SamplerDescriptor, ShaderModuleDescriptor,
    ShaderStages, StorageTextureAccess, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension, include_wgsl,
    util::{BufferInitDescriptor, DeviceExt},
};

use ignit_material_shader::MaterialShader;
use ignit_texture::{FilterMode, Texture, TextureSize};

mod error;
pub use error::*;

mod cache_file;
pub use cache_file::*;
mod star_map_cache;

mod skybox_type;
pub use skybox_type::*;

mod sampling_type;
pub use sampling_type::*;

mod descriptor;
pub use descriptor::*;

mod shader_lib;
pub use shader_lib::*;

static DYNAMIC_SKY_UPDATES: AtomicU64 = AtomicU64::new(0);

/// Returns the cumulative number of in-place dynamic sky updates.
pub fn dynamic_sky_updates() -> u64 {
    DYNAMIC_SKY_UPDATES.load(Ordering::Relaxed)
}

use ignit_material_shader::MaterialShaderDescriptor;
use ignit_texture::TextureDescriptor;

/// Maximum total time to spend polling for GPU work completion.
const GPU_POLL_TIMEOUT: Duration = Duration::from_secs(120);

/// Tile edge length (texels) used to split cubemap faces into small enough
/// dispatches to stay under the DX12 TDR timeout (~2 s).
/// 128 divides 1024 evenly, giving 8×8 = 64 tiles per face.
const TILE_SIZE: u32 = 128;
/// Wait for all submitted GPU work to complete, with a panic-safe wrapper.
///
/// WGPU 30.0.0 + DX12 panics internally (at `wgpu_core.rs:1924`) when the
/// device is lost during a `device.poll(Wait)`. We use
/// `catch_unwind(AssertUnwindSafe(...))` to prevent those panics from crashing
/// the application. If the device is genuinely lost we bail out early with
/// `Err` so the caller can abort the IBL pipeline gracefully.
///
/// Unlike a `Poll`-based busy-loop, this uses the real GPU fence wait so
/// submissions are properly serialised (no pile-up).
fn poll_wait(device: &Device, label: &str) -> Result<(), ()> {
    let start = std::time::Instant::now();
    loop {
        if start.elapsed() > GPU_POLL_TIMEOUT {
            warn!(
                "[IBL] Poll wait for '{}' timed out after {:?}",
                label, GPU_POLL_TIMEOUT
            );
            return Err(());
        }

        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            device.poll(wgpu::wgt::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
        })) {
            Ok(Ok(_)) => return Ok(()),
            Ok(Err(e)) => {
                warn!("[IBL] Wait error for '{}': {:?}. Retrying ...", label, e);
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(panic_payload) => {
                warn!(
                    "[IBL] Wait for '{}' panicked (device lost?): {:?}",
                    label, panic_payload
                );
                return Err(());
            }
        }
    }
}

/// Fixed size of the dynamic sky's irradiance cube. The analytic diffuse is
/// smooth, so a small cube is visually indistinguishable from a full-size one
/// while costing ~4× less per frame.
const DYNAMIC_SKY_DIFFUSE_SIZE: u32 = 128;

/// Reusable GPU state for in-place updates of a generated dynamic sky.
///
/// The specular cube is a static star map generated once. Only the `SkyParams`
/// uniform and the small analytic diffuse cube need updating, so
/// [`WorldEnvironment::update_sky_parameters`] never allocates, recompiles or
/// rewrites a full-size cube.
#[derive(Debug)]
struct DynamicSkyState {
    params_buffer: wgpu::Buffer,
    diffuse_bind_group: BindGroup,
    pipeline_diffuse: ComputePipeline,
    cube_face_size: u32,
    /// Star density baked into the static star map. A different value
    /// requires a full environment rebuild.
    star_density: f32,
    /// Set when the uniform changed and the diffuse cube needs re-baking.
    diffuse_pending: AtomicBool,
}

/// GPU resources for an active skybox and image-based lighting environment.
///
/// Owns the diffuse irradiance texture, the specular reflection cubemap with
/// roughness mip levels, and the material shader used to draw the skybox.
/// Create it with [`WorldEnvironment::from_descriptor`] and read its textures
/// through [`Self::ibl_diffuse`], [`Self::ibl_specular`], and
/// [`Self::material_shader`].
#[derive(Debug)]
pub struct WorldEnvironment {
    /// IBL (= Image Based Lighting) diffuse Texture.
    /// To be used for illuminating objects in the current [`World`].
    ///
    /// _Should_ only contain a single LoD/MipMap.
    ibl_diffuse: Texture,
    /// IBL (= Image Based Lighting) specular Texture.
    /// To be used for sky box rendering and imitating reflections.
    ///
    /// _Should_ contain multiple LoD/MipMap's.
    /// Each LoD makes the sampled reflection blurrier and rougher (* if sampled correctly).
    ibl_specular: Texture,
    /// [`MaterialShader`] to be used with this [`WorldEnvironment`].
    material_shader: MaterialShader,
    /// Present only for `WorldEnvironmentDescriptor::Generated { dynamic: true }`
    /// skies — enables cheap in-place [`WorldEnvironment::update_sky_parameters`].
    dynamic_state: Option<DynamicSkyState>,
    /// `SkyParams` uniform for non-dynamic `Generated` skies (dynamic skies
    /// reuse [`DynamicSkyState::params_buffer`]). Bound by the world bind group
    /// so the analytic skybox shader can evaluate `sky_color` per-pixel.
    sky_params_buffer: Option<wgpu::Buffer>,
    /// Upper-hemisphere star map for dynamic generated skies. Only the visible
    /// sky hemisphere is stored, so the texel budget is not wasted on the
    /// ground.
    star_map: Option<Texture>,
}

impl WorldEnvironment {
    /// Describes the bind group layout for equirectangular-to-cubemap IBL generation.
    ///
    /// Binding 0 is the source equirectangular texture, binding 1 is the
    /// write-only `Rgba16Float` `D2Array` cubemap output, and binding 2 is a
    /// uniform tile-offset buffer.
    pub fn bind_group_layout_descriptor() -> BindGroupLayoutDescriptor<'static> {
        BindGroupLayoutDescriptor {
            label: Some("Equirectangular to PBR IBL Environment Maps"),
            entries: &[
                // Input: Equirectangular Image as source
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // Output
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba16Float,
                        view_dimension: TextureViewDimension::D2Array,
                    },
                    count: None,
                },
                // Tile offset (used by the diffuse shader to split a face across
                // multiple dispatches; specular shader declares but ignores it).
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        }
    }

    /// Describes the bind group layout for specular cubemap mip generation.
    ///
    /// Bindings are the source cube view, a filtering sampler, and the
    /// write-only `Rgba16Float` `D2Array` mip output.
    pub fn bind_group_layout_descriptor_mip_mapping() -> BindGroupLayoutDescriptor<'static> {
        BindGroupLayoutDescriptor {
            label: Some("PBR IBL Specular Environment Mip Mapping"),
            entries: &[
                // Input: PBR IBL Specular with LoD = 0 generated as source
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                // Src sampler
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                // Output
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba16Float,
                        view_dimension: TextureViewDimension::D2Array,
                    },
                    count: None,
                },
            ],
        }
    }

    /// Describes the single uniform-buffer layout used by mip-map parameters.
    pub fn bind_group_layout_descriptor_buffer() -> BindGroupLayoutDescriptor<'static> {
        BindGroupLayoutDescriptor {
            label: Some("Mip Buffer Bind Group Layout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::COMPUTE,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        }
    }

    /// Describes the bind group layout for direct-to-cubemap sky generation.
    ///
    /// Binding 0 is the `SkyParams` uniform buffer and binding 1 is the
    /// write-only `Rgba16Float` `D2Array` cubemap output.
    pub fn bind_group_layout_descriptor_sky_cube() -> BindGroupLayoutDescriptor<'static> {
        BindGroupLayoutDescriptor {
            label: Some("Sky Generation (direct-to-cube)"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba16Float,
                        view_dimension: TextureViewDimension::D2Array,
                    },
                    count: None,
                },
            ],
        }
    }

    /// Logical, FileManager-cache-relative directory of the IBL disk cache.
    /// On desktop this resolves to the platform cache dir (`~/.cache`,
    /// `%LOCALAPPDATA%`, `~/Library/Caches`); on Android it lands in the app's
    /// internal cache storage.
    pub const IBL_CACHE_DIR: &'static str = "Ignit/IBLs";

    /// Returns the cache-relative path used to store IBL data for `descriptor`.
    ///
    /// The filename is derived from a stable hash of the descriptor so equal
    /// descriptors share the same cache entry.
    pub fn find_cache_file(descriptor: &WorldEnvironmentDescriptor) -> String {
        // Hash the descriptor to use as filename
        let mut hasher = DefaultHasher::new();
        descriptor.hash(&mut hasher);
        let hash = hasher.finish().to_string();

        format!("{}/{}", Self::IBL_CACHE_DIR, hash)
    }

    /// Creates a world environment from `descriptor`, using the disk IBL cache when possible.
    ///
    /// Dynamic generated skies bypass the cache and build reusable GPU state
    /// for in-place updates. Errors are returned for file, image, or texture
    /// processing failures.
    ///
    /// ```no_run
    /// # fn setup(device: &wgpu::Device, queue: &wgpu::Queue) {
    /// use ignit_world_environment::{WorldEnvironment, WorldEnvironmentDescriptor};
    ///
    /// let descriptor = WorldEnvironmentDescriptor::Generated {
    ///     cube_face_size: 512,
    ///     sampling_type: WorldEnvironmentDescriptor::DEFAULT_SAMPLING_TYPE,
    ///     custom_specular_mip_level_count: None,
    ///     parameters: None,
    ///     dynamic: false,
    /// };
    /// let environment =
    ///     WorldEnvironment::from_descriptor(&descriptor, None, device, queue).unwrap();
    /// let _diffuse = environment.ibl_diffuse();
    /// # }
    /// ```
    pub fn from_descriptor(
        descriptor: &WorldEnvironmentDescriptor,
        surface_texture_format: Option<TextureFormat>,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, Box<dyn Error>> {
        // Dynamic generated skies are expected to change frequently, so the
        // disk cache is bypassed entirely — every change regenerates in memory.
        let dynamic = matches!(
            descriptor,
            WorldEnvironmentDescriptor::Generated { dynamic: true, .. }
        );

        // Generated skies use the analytic skybox (per-pixel `sky_color`);
        // file/data environments keep the texture-sampled skybox.
        let generated = matches!(descriptor, WorldEnvironmentDescriptor::Generated { .. });

        // Dynamic generated skies update in place and do not use the static
        // IBL disk cache, so avoid hashing the descriptor for it at all.
        let cache_file = if dynamic {
            None
        } else {
            let path = Self::find_cache_file(descriptor);
            debug!("Cache file: {:?}", path);
            Some(path)
        };

        // Try loading cache file
        let (pbr_ibl_diffuse, pbr_ibl_specular, write_to_cache) = if dynamic {
            let (x, y) = Self::make_from_descriptor(descriptor, device, queue)?;
            (x, y, false)
        } else {
            let cache_file = cache_file.as_deref().expect("non-dynamic cache path");
            match CacheFile::from_path(cache_file) {
                Ok(cache_file) => {
                    let (pbr_ibl_diffuse, pbr_ibl_specular) =
                        cache_file.make_textures(descriptor, device, queue);

                    info!("Using cached WorldEnvironment/IBL!");
                    debug!(
                        "Cached PBR IBL Diffuse Size: {:?} + Mip Levels: {:?}",
                        pbr_ibl_diffuse.texture().size(),
                        pbr_ibl_diffuse.texture().mip_level_count()
                    );
                    debug!(
                        "Cached PBR IBL Specular Size: {:?} + Mip Levels: {:?}",
                        pbr_ibl_specular.texture().size(),
                        pbr_ibl_specular.texture().mip_level_count()
                    );

                    (pbr_ibl_diffuse, pbr_ibl_specular, false)
                }
                Err(e) => {
                    warn!(
                        "WorldEnvironment::IBL cache failed to load, is corrupt or doesn't exist! Will continue generating IBL from HDRI. This may take a few seconds. Error: {e:?}"
                    );

                    let (x, y) = Self::make_from_descriptor(descriptor, device, queue)?;
                    (x, y, true)
                }
            }
        };

        let shader = Self::make_material_shader(generated, surface_texture_format, device, queue)?;

        let mut s = Self {
            ibl_diffuse: pbr_ibl_diffuse,
            ibl_specular: pbr_ibl_specular,
            material_shader: shader,
            dynamic_state: None,
            sky_params_buffer: None,
            star_map: None,
        };

        // Dynamic skies update their textures in place, so build the reusable
        // GPU state (pipelines, bind groups, parameter buffer) up-front.
        if dynamic {
            let state = match descriptor {
                WorldEnvironmentDescriptor::Generated {
                    cube_face_size,
                    parameters,
                    ..
                } => Some(Self::build_dynamic_state(
                    &s,
                    parameters
                        .as_ref()
                        .unwrap_or(&GeneratedSkyParameters::default()),
                    *cube_face_size,
                    device,
                )),
                _ => None,
            };
            s.dynamic_state = state;

            if let WorldEnvironmentDescriptor::Generated {
                cube_face_size,
                parameters,
                ..
            } = descriptor
            {
                let default_params = GeneratedSkyParameters::default();
                let params = parameters.as_ref().unwrap_or(&default_params);
                s.star_map = Some(Self::make_star_map(params, *cube_face_size, device, queue)?);
                if std::env::var_os("IGNIT_DUMP_SKY_STARS").is_some() {
                    Self::dump_star_map(
                        s.star_map.as_ref().expect("dynamic star map"),
                        device,
                        queue,
                    );
                }
            }
        }

        // Static generated skies keep their `SkyParams` uniform for the
        // analytic skybox. Dynamic skies fall back to
        // `DynamicSkyState::params_buffer` (rewritten every frame).
        if !dynamic && let WorldEnvironmentDescriptor::Generated { parameters, .. } = descriptor {
            s.sky_params_buffer = Some(Self::make_sky_parameters_buffer(
                parameters
                    .as_ref()
                    .unwrap_or(&GeneratedSkyParameters::default()),
                device,
            ));
        }

        if write_to_cache
            && let Some(cache_file) = cache_file.as_deref()
            && let Err(e) = s.write_to_cache(cache_file, device, queue)
        {
            warn!("[IBL] Failed to write IBL cache (non-fatal): {e:?}");
        }

        Ok(s)
    }

    /// Size of the static star cubemap used by dynamic generated skies.
    ///
    /// A star's Gaussian footprint is sub-texel at the descriptor's 512² sky
    /// cube. Doubling the star map keeps the reflected star field from looking
    /// sparse; mobile keeps the descriptor size so the extra memory stays
    /// bounded.
    fn dynamic_star_size(cube_face_size: u32) -> u32 {
        cube_face_size
            .saturating_mul(2)
            .min(1024)
            .max(cube_face_size)
    }

    fn calculate_specular_mip_level_count(
        cube_face_size: u32,
        requested_mip_level_count: Option<&u32>,
    ) -> u32 {
        let max_possible_mip_levels = cube_face_size.ilog2() + 1;

        // Use a reasonable default of 7 levels (base level + 6 additional mipmap levels)
        // instead of generating the maximum possible number of mipmap levels
        // This provides good quality reflections while avoiding unnecessary computation
        // for very small mip levels (1x1, 2x2, 4x4) that don't contribute much to visual quality
        let reasonable_default_mip_levels = 7.min(max_possible_mip_levels);

        let requested_mip_levels = requested_mip_level_count
            .copied()
            .unwrap_or(reasonable_default_mip_levels);
        let clamped_mip_levels = requested_mip_levels.min(max_possible_mip_levels);

        if let Some(requested) = requested_mip_level_count
            && *requested > max_possible_mip_levels
        {
            warn!(
                "Requested specular mip level count {requested} exceeds maximum possible {max_possible_mip_levels} for cube face size {cube_face_size}. Clamping to {clamped_mip_levels}."
            );
        }

        clamped_mip_levels
    }

    /// Generates diffuse and specular IBL cube textures for `descriptor`.
    ///
    /// Returns an error for [`WorldEnvironmentDescriptor::None`], which has no
    /// GPU environment to generate, and propagates failures from file, image,
    /// and texture processing.
    pub fn make_from_descriptor(
        descriptor: &WorldEnvironmentDescriptor,
        device: &Device,
        queue: &Queue,
    ) -> Result<(Texture, Texture), Box<dyn Error>> {
        match descriptor {
            WorldEnvironmentDescriptor::FromFile {
                cube_face_size,
                path,
                sampling_type,
                custom_specular_mip_level_count: specular_mip_level_count,
            } => {
                let clamped_mip_levels = Self::calculate_specular_mip_level_count(
                    *cube_face_size,
                    specular_mip_level_count.as_ref(),
                );

                Self::radiance_hdr_file(
                    path,
                    *cube_face_size,
                    sampling_type,
                    clamped_mip_levels,
                    device,
                    queue,
                )
            }
            WorldEnvironmentDescriptor::FromData {
                cube_face_size,
                data,
                size,
                sampling_type,
                specular_mip_level_count,
            } => {
                let clamped_mip_levels = Self::calculate_specular_mip_level_count(
                    *cube_face_size,
                    specular_mip_level_count.as_ref(),
                );

                Self::radiance_hdr_vec(
                    data,
                    *size,
                    *cube_face_size,
                    sampling_type,
                    clamped_mip_levels,
                    device,
                    queue,
                )
            }
            WorldEnvironmentDescriptor::Generated {
                cube_face_size,
                sampling_type,
                custom_specular_mip_level_count: specular_mip_level_count,
                parameters,
                dynamic,
                ..
            } => {
                let specular_size = if *dynamic {
                    Self::dynamic_star_size(*cube_face_size)
                } else {
                    *cube_face_size
                };
                let clamped_mip_levels = Self::calculate_specular_mip_level_count(
                    specular_size,
                    specular_mip_level_count.as_ref(),
                );

                Self::make_ibl_from_sky_parameters(
                    parameters
                        .as_ref()
                        .unwrap_or(&GeneratedSkyParameters::default()),
                    specular_size,
                    // Dynamic skies regenerate their diffuse every frame, so a
                    // smaller cube keeps the per-frame cost flat.
                    if *dynamic {
                        DYNAMIC_SKY_DIFFUSE_SIZE
                    } else {
                        *cube_face_size
                    },
                    sampling_type,
                    clamped_mip_levels,
                    *dynamic,
                    device,
                    queue,
                )
            }
            WorldEnvironmentDescriptor::None => Err(Box::new(WorldEnvironmentError::msg(
                "WorldEnvironmentDescriptor::None should not reach make_from_descriptor",
            ))),
        }
    }

    /// Loads an equirectangular HDR image from asset storage and builds IBL cubemaps.
    ///
    /// `dst_size` is the cube face edge length in texels and `sampling_type`
    /// selects how specular mip levels are filtered.
    pub fn radiance_hdr_file(
        file_path: &str,
        dst_size: u32,
        sampling_type: &SamplingType,
        specular_mip_level_count: u32,
        device: &Device,
        queue: &Queue,
    ) -> Result<(Texture, Texture), Box<dyn Error>> {
        let file_manager = FileManager::global().map_err(WorldEnvironmentError::Fs)?;
        let bytes = file_manager
            .read_asset_bytes(file_path)
            .map_err(WorldEnvironmentError::Fs)?;

        let img = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(WorldEnvironmentError::IO)?
            .decode()
            .map_err(WorldEnvironmentError::Image)?;

        let width = img.dimensions().0;
        let height = img.dimensions().1;

        let data: Vec<u8> = img
            .into_rgba32f()
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();

        Self::radiance_hdr_vec(
            &data,
            Vector2 {
                x: width,
                y: height,
            },
            dst_size,
            sampling_type,
            specular_mip_level_count,
            device,
            queue,
        )
    }

    /// Builds IBL cubemaps from raw RGBA32F equirectangular pixel data.
    ///
    /// `data` must contain `src_size.x * src_size.y * 4` little-endian `f32`
    /// channels. The return value is `(diffuse, specular)`.
    pub fn radiance_hdr_vec(
        data: &[u8],
        src_size: Vector2<u32>,
        dst_size: u32,
        sampling_type: &SamplingType,
        specular_mip_level_count: u32,
        device: &Device,
        queue: &Queue,
    ) -> Result<(Texture, Texture), Box<dyn Error>> {
        let src_texture = Texture::from_descriptors_and_data(
            &wgpu::TextureDescriptor {
                label: Some("Equirectangular SRC"),
                size: Extent3d {
                    width: src_size.x,
                    height: src_size.y,
                    ..Default::default()
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba32Float,
                usage: TextureUsages::STORAGE_BINDING
                    | TextureUsages::TEXTURE_BINDING
                    | TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            &TextureViewDescriptor::default(),
            &SamplerDescriptor {
                label: Some("Equirectangular SRC Sampler"),
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                address_mode_w: AddressMode::ClampToEdge,
                mag_filter: WFilterMode::Linear,
                min_filter: WFilterMode::Linear,
                mipmap_filter: MipmapFilterMode::Linear,
                compare: Some(CompareFunction::Always),
                ..Default::default()
            },
            Some((
                data,
                Extent3d {
                    width: src_size.x,
                    height: src_size.y,
                    ..Default::default()
                },
            )),
            device,
            queue,
        )?;

        let bind_group_layout =
            device.create_bind_group_layout(&Self::bind_group_layout_descriptor());

        // Phase 1a: Generate diffuse irradiance map.
        // Each face is split into tiles to stay under the DX12 TDR timeout.
        let diffuse = Self::dispatch_ibl_cubemap_per_face(
            dst_size,
            "PBR IBL Diffuse",
            &bind_group_layout,
            src_texture.view(),
            include_wgsl!("make_ibl_diffuse.wgsl"),
            TextureFormat::Rgba16Float,
            1,
            TILE_SIZE,
            device,
            queue,
        )?;

        // Phase 1b: Generate raw specular (LoD 0).
        // This shader is very fast (1 sample/texel), so no tiling needed.
        let raw_specular = Self::dispatch_ibl_cubemap_per_face(
            dst_size,
            "PBR IBL Specular without LoDs",
            &bind_group_layout,
            src_texture.view(),
            include_wgsl!("make_ibl_specular.wgsl"),
            TextureFormat::Rgba16Float,
            specular_mip_level_count,
            dst_size,
            device,
            queue,
        )?;

        // Phase 2: Generate specular mip maps — each mip level is submitted
        //           separately to stay under the Windows/DX12 TDR timeout.
        let specular = Self::generate_specular_mip_maps_incremental(
            &raw_specular,
            sampling_type,
            specular_mip_level_count,
            device,
            queue,
        )?;

        Ok((diffuse, specular))
    }

    /// Generates the analytic time-of-day sky as a full IBL environment.
    ///
    /// This is the *fast* path: the sky is written **directly** into the cube
    /// faces (no equirectangular intermediate) and the diffuse irradiance is
    /// computed analytically (deterministic Fibonacci-sphere quadrature +
    /// closed-form sun/moon disks) instead of an 8192-sample Monte Carlo
    /// convolution.  Both shaders share the same `sky_color` function, so the
    /// skybox and the irradiance are always consistent.
    #[allow(clippy::too_many_arguments)]
    fn make_ibl_from_sky_parameters(
        params: &GeneratedSkyParameters,
        dst_size: u32,
        diffuse_size: u32,
        sampling_type: &SamplingType,
        specular_mip_level_count: u32,
        dynamic: bool,
        device: &Device,
        queue: &Queue,
    ) -> Result<(Texture, Texture), Box<dyn Error>> {
        let bind_group_layout =
            device.create_bind_group_layout(&Self::bind_group_layout_descriptor_sky_cube());

        let params_buffer = Self::make_sky_parameters_buffer(params, device);

        // Phase 1: Generate diffuse irradiance analytically, direct-to-cube.
        let diffuse = Self::dispatch_sky_cube(
            diffuse_size,
            "Generated Sky Diffuse (analytic)",
            &bind_group_layout,
            &params_buffer,
            include_str!("make_ibl_diffuse_analytic.wgsl"),
            TextureFormat::Rgba16Float,
            1,
            device,
            queue,
        )?;

        // Dynamic skies use the separate upper-hemisphere star map; only the
        // diffuse cube is baked into the IBL cube. A 1×1 placeholder keeps the
        // world bind-group's cube binding valid for the mode-0 path.
        let specular = if dynamic {
            Texture::create_empty_cube_texture(
                Some("Dynamic Sky Specular Placeholder"),
                Vector2::new(1, 1),
                TextureFormat::Rgba16Float,
                TextureUsages::TEXTURE_BINDING,
                1,
                device,
            )
        } else {
            let raw_specular = Self::dispatch_sky_cube(
                dst_size,
                "Generated Sky Specular (direct-to-cube)",
                &bind_group_layout,
                &params_buffer,
                include_str!("generate_sky_cube.wgsl"),
                TextureFormat::Rgba16Float,
                specular_mip_level_count,
                device,
                queue,
            )?;
            Self::generate_specular_mip_maps_incremental(
                &raw_specular,
                sampling_type,
                specular_mip_level_count,
                device,
                queue,
            )?
        };

        Ok((diffuse, specular))
    }

    /// Size of the upper-hemisphere star map for a descriptor cube size.
    fn star_map_size(cube_face_size: u32) -> (u32, u32) {
        // The map only feeds reflected stars; the analytic skybox does not
        // sample it. 4096x1024 on desktop and 2048x512 on mobile keep the
        // star field dense while cutting memory and generation cost 4x.
        let width = cube_face_size.saturating_mul(8).min(4096);
        let height = cube_face_size.saturating_mul(2).min(1024);
        (width.max(4), height.max(2))
    }

    /// Builds the upper-hemisphere star map used by dynamic generated skies.
    fn make_star_map(
        params: &GeneratedSkyParameters,
        cube_face_size: u32,
        device: &Device,
        queue: &Queue,
    ) -> Result<Texture, Box<dyn Error>> {
        let (width, height) = Self::star_map_size(cube_face_size);
        let mip_count = 6u32.min(width.ilog2() + 1).min(height.ilog2() + 1);
        let cache_path = star_map_cache::cache_path(width, height, mip_count, params.star_density);
        if let Some(map) =
            star_map_cache::load(&cache_path, width, height, mip_count, device, queue)
        {
            debug!("Using cached dynamic sky star map: {cache_path}");
            return Ok(map);
        }
        let map = star_map_cache::create_texture(width, height, mip_count, device);

        let map_mip0_view = map.texture().create_view(&TextureViewDescriptor {
            label: Some("Dynamic Sky Star Map mip0"),
            dimension: Some(TextureViewDimension::D2),
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });

        let params_buffer = Self::make_sky_parameters_buffer(params, device);

        let generate_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Sky Star Map Generate Layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba8Unorm,
                        view_dimension: TextureViewDimension::D2,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let generate_source = format!(
            "{}\n{}",
            include_str!("sky_common.wgsl"),
            include_str!("generate_star_map.wgsl")
        );
        let generate_pipeline = Self::make_compute_pipeline(
            &[Some(&generate_layout)],
            ShaderModuleDescriptor {
                label: Some("Dynamic Sky Star Map Generate"),
                source: wgpu::ShaderSource::Wgsl(generate_source.into()),
            },
            "main",
            device,
        );
        // Split the star map into bounded tiles so each dispatch stays far
        // below driver watchdog limits while keeping the exact same shader
        // math. The per-tile origin uses a dynamic uniform offset.
        const STAR_MAP_TILE_SIZE: u32 = 128;
        let tiles_x = width.div_ceil(STAR_MAP_TILE_SIZE);
        let tiles_y = height.div_ceil(STAR_MAP_TILE_SIZE);
        let tile_count = tiles_x * tiles_y;
        let tile_stride = device.limits().min_uniform_buffer_offset_alignment.max(16);
        let tile_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Sky Star Map Tile Offsets"),
            size: u64::from(tile_stride) * u64::from(tile_count),
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut tile_data = vec![0u8; (tile_stride * tile_count) as usize];
        for tile_y in 0..tiles_y {
            for tile_x in 0..tiles_x {
                let index = tile_y * tiles_x + tile_x;
                let offset = (index * tile_stride) as usize;
                tile_data[offset..offset + 4]
                    .copy_from_slice(&(tile_x * STAR_MAP_TILE_SIZE).to_le_bytes());
                tile_data[offset + 4..offset + 8]
                    .copy_from_slice(&(tile_y * STAR_MAP_TILE_SIZE).to_le_bytes());
            }
        }
        queue.write_buffer(&tile_buffer, 0, &tile_data);

        let generate_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Sky Star Map Generate Bind Group"),
            layout: &generate_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Buffer(params_buffer.as_entire_buffer_binding()),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&map_mip0_view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &tile_buffer,
                        offset: 0,
                        size: NonZero::new(16),
                    }),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        for tile_index in 0..tile_count {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("Dynamic Sky Star Map Generate"),
                ..Default::default()
            });
            pass.set_pipeline(&generate_pipeline);
            pass.set_bind_group(0, &generate_bind_group, &[tile_index * tile_stride]);
            pass.dispatch_workgroups(
                STAR_MAP_TILE_SIZE.div_ceil(8),
                STAR_MAP_TILE_SIZE.div_ceil(8),
                1,
            );
        }

        let mip_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Sky Star Map Mip Layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba8Unorm,
                        view_dimension: TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let mip_pipeline = Self::make_compute_pipeline(
            &[Some(&mip_layout)],
            include_wgsl!("star_map_mips.wgsl"),
            "main",
            device,
        );
        for mip_level in 1..mip_count {
            let source_view = map.texture().create_view(&TextureViewDescriptor {
                label: Some("Dynamic Sky Star Map mip src"),
                dimension: Some(TextureViewDimension::D2),
                base_mip_level: mip_level - 1,
                mip_level_count: Some(1),
                ..Default::default()
            });
            let target_view = map.texture().create_view(&TextureViewDescriptor {
                label: Some("Dynamic Sky Star Map mip dst"),
                dimension: Some(TextureViewDimension::D2),
                base_mip_level: mip_level,
                mip_level_count: Some(1),
                ..Default::default()
            });
            let bind_group = device.create_bind_group(&BindGroupDescriptor {
                label: Some("Sky Star Map Mip Bind Group"),
                layout: &mip_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::TextureView(&source_view),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::TextureView(&target_view),
                    },
                ],
            });
            let mip_width = (width >> mip_level).max(1);
            let mip_height = (height >> mip_level).max(1);
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("Dynamic Sky Star Map Mip"),
                ..Default::default()
            });
            pass.set_pipeline(&mip_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(mip_width.div_ceil(8), mip_height.div_ceil(8), 1);
        }
        queue.submit([encoder.finish()]);

        if let Err(error) = star_map_cache::store(&cache_path, &map, device, queue) {
            warn!("[Sky] Failed to write star map cache (non-fatal): {error:?}");
        }

        Ok(map)
    }

    /// Debug helper: writes the upper-hemisphere star map to
    /// `Logs/sky_stars.png`.
    fn dump_star_map(map: &Texture, device: &Device, queue: &Queue) {
        let size = map.texture().size();
        let (width, height) = (size.width, size.height);
        let row_bytes = width * 4;
        let padded = row_bytes.div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Sky Star Map Readback"),
            size: u64::from(padded) * u64::from(height),
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: map.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        if poll_wait(device, "Sky star map readback").is_err() {
            return;
        }

        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        if poll_wait(device, "Sky star map map").is_err() {
            return;
        }
        if !matches!(receiver.recv(), Ok(Ok(()))) {
            warn!("Failed to map the sky star map");
            return;
        }

        let data = match slice.get_mapped_range() {
            Ok(data) => data,
            Err(error) => {
                warn!("Failed to read the mapped sky star map: {error:?}");
                return;
            }
        };
        let row_bytes = row_bytes as usize;
        let padded = padded as usize;
        let mut pixels = vec![0u8; row_bytes * height as usize];
        for row in 0..height as usize {
            let src = row * padded;
            let dst = row * row_bytes;
            pixels[dst..dst + row_bytes].copy_from_slice(&data[src..src + row_bytes]);
        }
        drop(data);
        buffer.unmap();

        // Match the old cubemap dump so faint stars are visible: the map is
        // linear Rgba8, and a raw save would look almost black.
        for pixel in pixels.chunks_mut(4) {
            for channel in &mut pixel[..3] {
                let value = (*channel as f32 / 255.0 * 4.0).clamp(0.0, 1.0);
                *channel = (value.powf(0.45) * 255.0).round() as u8;
            }
        }

        let _ = std::fs::create_dir_all("Logs");
        let path = "Logs/sky_stars.png";
        match image::save_buffer(path, &pixels, width, height, image::ColorType::Rgba8) {
            Ok(()) => info!("Dumped sky star map to {path} ({width}x{height})"),
            Err(error) => warn!("Failed to write {path}: {error:?}"),
        }
    }

    /// Builds the reusable GPU state needed by [`WorldEnvironment::update_sky_parameters`].
    ///
    /// This is done once when a `Generated { dynamic: true }` environment is
    /// created, so subsequent per-frame updates never recompile pipelines,
    /// allocate textures or block on `poll_wait`.
    #[allow(clippy::too_many_arguments)]
    fn build_dynamic_state(
        env: &WorldEnvironment,
        params: &GeneratedSkyParameters,
        cube_face_size: u32,
        device: &Device,
    ) -> DynamicSkyState {
        let sky_layout =
            device.create_bind_group_layout(&Self::bind_group_layout_descriptor_sky_cube());

        let params_buffer = Self::make_sky_parameters_buffer_with_mode(params, 1.0, device);

        let diffuse_source = format!(
            "{}\n{}",
            include_str!("sky_common.wgsl"),
            include_str!("make_ibl_diffuse_analytic.wgsl")
        );
        let pipeline_diffuse = Self::make_compute_pipeline(
            &[Some(&sky_layout)],
            ShaderModuleDescriptor {
                label: Some("Dynamic Sky Diffuse"),
                source: wgpu::ShaderSource::Wgsl(diffuse_source.into()),
            },
            "main",
            device,
        );

        let diffuse = env.ibl_diffuse();

        let diffuse_dst_view = diffuse.texture().create_view(&TextureViewDescriptor {
            label: Some("Dynamic Sky Diffuse dst"),
            dimension: Some(TextureViewDimension::D2Array),
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let diffuse_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Dynamic Sky Diffuse Bind Group"),
            layout: &sky_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Buffer(params_buffer.as_entire_buffer_binding()),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&diffuse_dst_view),
                },
            ],
        });

        DynamicSkyState {
            params_buffer,
            diffuse_bind_group,
            pipeline_diffuse,
            cube_face_size,
            star_density: params.star_density,
            diffuse_pending: AtomicBool::new(false),
        }
    }

    /// In-place update of a generated dynamic sky.
    ///
    /// Only the `SkyParams` uniform and the small analytic diffuse cube are
    /// refreshed. The specular cube is a static star map; the gradient and the
    /// moving sun/moon are evaluated analytically in the PBR shaders, so no
    /// full-size cube or mip level is rewritten while the sky clock runs.
    ///
    /// The cloud deck is kept still. Use
    /// [`Self::update_sky_parameters_with_cloud_drift`] to scroll it.
    ///
    /// Only valid for environments created from
    /// `WorldEnvironmentDescriptor::Generated { dynamic: true }`.
    pub fn update_sky_parameters(
        &self,
        params: &GeneratedSkyParameters,
        device: &Device,
        queue: &Queue,
    ) {
        self.update_sky_parameters_with_cloud_drift(params, [0.0; 2], device, queue);
    }

    /// In-place update of a generated dynamic sky with a scrolling cloud deck.
    ///
    /// `cloud_drift` is the accumulated noise-space drift in world XZ. The
    /// caller integrates it from the layer's wind velocity, so changing the
    /// wind speed does not jump the deck. Zero drift freezes it.
    ///
    /// The uniform update is recorded immediately; the diffuse bake is queued
    /// and recorded into the next renderer command buffer by
    /// [`Self::record_pending_dynamic_sky_update`], avoiding a separate encoder
    /// and queue submission for every update.
    ///
    /// Only valid for environments created from
    /// `WorldEnvironmentDescriptor::Generated { dynamic: true }`.
    pub fn update_sky_parameters_with_cloud_drift(
        &self,
        params: &GeneratedSkyParameters,
        cloud_drift: [f32; 2],
        _device: &Device,
        queue: &Queue,
    ) {
        let Some(state) = &self.dynamic_state else {
            warn!("update_sky_parameters called on a non-dynamic WorldEnvironment");
            return;
        };

        DYNAMIC_SKY_UPDATES.fetch_add(1, Ordering::Relaxed);

        let data = Self::make_sky_parameters_data_with_cloud_drift(params, 1.0, cloud_drift);
        queue.write_buffer(&state.params_buffer, 0, &data);
        state.diffuse_pending.store(true, Ordering::Release);
    }

    /// Records the deferred dynamic-sky diffuse bake into `encoder`, if one is
    /// pending.
    ///
    /// The renderer calls this once per frame before the sky pass so the
    /// compute dispatch shares the frame's command buffer and submission
    /// instead of creating its own. Returns whether a dispatch was recorded.
    pub fn record_pending_dynamic_sky_update(&self, encoder: &mut CommandEncoder) -> bool {
        let Some(state) = &self.dynamic_state else {
            return false;
        };
        if !state.diffuse_pending.swap(false, Ordering::AcqRel) {
            return false;
        }

        let workgroup_size = 8u32;
        // The analytic diffuse is regenerated at a fixed smaller size (see
        // `DYNAMIC_SKY_DIFFUSE_SIZE`) — dispatch at the actual cube resolution.
        let diffuse_size = self.ibl_diffuse.texture().size().width;
        let diffuse_wg = diffuse_size.div_ceil(workgroup_size);

        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
            label: Some("Dynamic Sky: Diffuse"),
            ..Default::default()
        });
        pass.set_pipeline(&state.pipeline_diffuse);
        pass.set_bind_group(0, &state.diffuse_bind_group, &[]);
        pass.dispatch_workgroups(diffuse_wg, diffuse_wg, 6);
        true
    }

    /// Whether this environment can be updated in-place from `descriptor` —
    /// i.e. it was created as a `Generated { dynamic: true }` sky of matching
    /// cube size, mip count and sampling type.
    pub fn can_update_dynamic_sky(&self, descriptor: &WorldEnvironmentDescriptor) -> bool {
        let Some(state) = &self.dynamic_state else {
            return false;
        };
        match descriptor {
            WorldEnvironmentDescriptor::Generated {
                cube_face_size,
                dynamic: true,
                parameters,
                ..
            } => {
                let star_density = parameters
                    .as_ref()
                    .map(|params| params.star_density)
                    .unwrap_or_else(|| GeneratedSkyParameters::default().star_density);
                state.cube_face_size == *cube_face_size
                    && (state.star_density - star_density).abs() < 1.0e-6
            }
            _ => false,
        }
    }

    /// Dispatches a sky-generation compute shader that writes directly into a
    /// cubemap (all 6 faces in a single dispatch, selected by `gid.z`).
    ///
    /// The shader source is the concatenation of `sky_common.wgsl` (shared
    /// `SkyParams` + `sky_color`) and the given entry shader.
    #[allow(clippy::too_many_arguments)]
    fn dispatch_sky_cube(
        dst_size: u32,
        label: &str,
        bind_group_layout: &BindGroupLayout,
        params_buffer: &wgpu::Buffer,
        entry_shader: &'static str,
        format: TextureFormat,
        mip_level_count: u32,
        device: &Device,
        queue: &Queue,
    ) -> Result<Texture, Box<dyn Error>> {
        let source = format!("{}\n{}", include_str!("sky_common.wgsl"), entry_shader);
        let pipeline = Self::make_compute_pipeline(
            &[Some(bind_group_layout)],
            ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            },
            "main",
            device,
        );

        let dst_texture = Texture::create_empty_cube_texture(
            Some(label),
            Vector2 {
                x: dst_size,
                y: dst_size,
            },
            format,
            TextureUsages::STORAGE_BINDING
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC,
            mip_level_count,
            device,
        );

        // Full D2Array view covering all 6 faces (single mip level — storage
        // texture bindings cannot span multiple mips).
        let dst_view = dst_texture.texture().create_view(&TextureViewDescriptor {
            label: Some(&format!("{label} full D2Array view")),
            dimension: Some(TextureViewDimension::D2Array),
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });

        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some(label),
            layout: bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Buffer(params_buffer.as_entire_buffer_binding()),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&dst_view),
                },
            ],
        });

        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some(label),
                ..Default::default()
            });

            let workgroup_size = 8u32;
            let wg_x = dst_size.div_ceil(workgroup_size);
            let wg_y = dst_size.div_ceil(workgroup_size);

            debug!("{label} ({}², {mip_level_count} mips) ...", dst_size);

            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 6);
        }
        queue.submit([encoder.finish()]);
        poll_wait(device, label).map_err(|_| format!("{label} failed"))?;

        Ok(dst_texture)
    }

    /// Helper: dispatches a cubemap-generating compute shader one face at a
    /// time.  Heavy shaders (diffuse) are further split into tiles so that no
    /// single GPU dispatch exceeds the DX12 TDR timeout.
    ///
    /// Pass `tile_size >= dst_size` to skip tiling (e.g. for the specular
    /// base shader which takes <1 ms per face).
    #[allow(clippy::too_many_arguments)]
    fn dispatch_ibl_cubemap_per_face(
        dst_size: u32,
        label: &str,
        bind_group_layout: &BindGroupLayout,
        src_view: &TextureView,
        shader: ShaderModuleDescriptor<'static>,
        format: TextureFormat,
        mip_level_count: u32,
        tile_size: u32,
        device: &Device,
        queue: &Queue,
    ) -> Result<Texture, Box<dyn Error>> {
        let pipeline =
            Self::make_compute_pipeline(&[Some(bind_group_layout)], shader, "main", device);

        let dst_texture = Texture::create_empty_cube_texture(
            Some(label),
            Vector2 {
                x: dst_size,
                y: dst_size,
            },
            format,
            TextureUsages::STORAGE_BINDING
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC,
            mip_level_count,
            device,
        );

        let workgroup_size = 8u32;
        let tiles = dst_size.div_ceil(tile_size);

        for face in 0..6 {
            let dst_view = dst_texture.texture().create_view(&TextureViewDescriptor {
                label: Some(&format!("{label} face {face}")),
                dimension: Some(TextureViewDimension::D2Array),
                base_array_layer: face,
                array_layer_count: Some(1),
                base_mip_level: 0,
                mip_level_count: Some(1),
                ..Default::default()
            });

            // One reusable uniform buffer per face — updated via
            // `queue.write_buffer` before each tile.
            let offset_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("{label} face {face} offset")),
                size: 16,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            debug!("{label} face {face} ...");

            for ty in 0..tiles {
                for tx in 0..tiles {
                    let tile_x = tx * tile_size;
                    let tile_y = ty * tile_size;
                    let wg_x = tile_size.min(dst_size - tile_x).div_ceil(workgroup_size);
                    let wg_y = tile_size.min(dst_size - tile_y).div_ceil(workgroup_size);

                    let mut buf = [0u8; 16];
                    buf[..4].copy_from_slice(&tile_x.to_ne_bytes());
                    buf[4..8].copy_from_slice(&tile_y.to_ne_bytes());
                    buf[8..12].copy_from_slice(&face.to_ne_bytes());
                    queue.write_buffer(&offset_buffer, 0, &buf);

                    let bind_group = device.create_bind_group(&BindGroupDescriptor {
                        label: Some(&format!("{label} face {face} tile {tx}x{ty}")),
                        layout: bind_group_layout,
                        entries: &[
                            BindGroupEntry {
                                binding: 0,
                                resource: BindingResource::TextureView(src_view),
                            },
                            BindGroupEntry {
                                binding: 1,
                                resource: BindingResource::TextureView(&dst_view),
                            },
                            BindGroupEntry {
                                binding: 2,
                                resource: BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: &offset_buffer,
                                    offset: 0,
                                    size: None,
                                }),
                            },
                        ],
                    });

                    let mut encoder = device.create_command_encoder(&Default::default());
                    {
                        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                            label: Some(&format!("{label} face {face} tile {tx}x{ty}")),
                            ..Default::default()
                        });
                        pass.set_pipeline(&pipeline);
                        pass.set_bind_group(0, &bind_group, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                    queue.submit([encoder.finish()]);
                    poll_wait(device, &format!("{label} face {face} tile {tx}x{ty}"))
                        .map_err(|_| format!("{label} failed on face {face}"))?;
                }
            }
        }

        Ok(dst_texture)
    }

    fn generate_specular_mip_maps_incremental(
        src_specular_ibl: &Texture,
        sampling_type: &SamplingType,
        specular_mip_level_count: u32,
        device: &Device,
        queue: &Queue,
    ) -> Result<Texture, Box<dyn Error>> {
        let bind_group_layout =
            device.create_bind_group_layout(&Self::bind_group_layout_descriptor_mip_mapping());
        let mip_buffer_bind_group_layout =
            device.create_bind_group_layout(&Self::bind_group_layout_descriptor_buffer());

        let pipeline = Self::make_compute_pipeline(
            &[
                Some(&bind_group_layout),
                Some(&mip_buffer_bind_group_layout),
            ],
            include_wgsl!("make_mip_maps.wgsl"),
            "main",
            device,
        );

        let max_mip_levels = specular_mip_level_count;

        let dst_texture = Texture::create_empty_cube_texture(
            Some("PBR IBL Specular with LoDs"),
            Vector2 {
                x: src_specular_ibl.texture().width(),
                y: src_specular_ibl.texture().height(),
            },
            TextureFormat::Rgba16Float,
            TextureUsages::STORAGE_BINDING
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST,
            max_mip_levels,
            device,
        );

        let dst_size = dst_texture.texture().size();

        // LoD 0 must be a copy, not a filtered tap. The mip shader's sparse
        // Gaussian taps are fine for smooth HDR skies but lose sub-texel
        // stars, which would make reflected star fields vanish at mip 0.
        {
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: src_specular_ibl.texture(),
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: dst_texture.texture(),
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                src_specular_ibl.texture().size(),
            );
            queue.submit([encoder.finish()]);
        }

        for mip_level in 1..max_mip_levels {
            let dst_view = dst_texture.texture().create_view(&TextureViewDescriptor {
                label: Some("PBR IBL Specular LoD processing view"),
                dimension: Some(TextureViewDimension::D2Array),
                base_mip_level: mip_level,
                mip_level_count: Some(1),
                ..Default::default()
            });

            let bind_group = device.create_bind_group(&BindGroupDescriptor {
                label: Some("World Environment Processing Bind Group for PBR IBL Specular Mip"),
                layout: &bind_group_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::TextureView(src_specular_ibl.view()),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::Sampler(src_specular_ibl.sampler()),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::TextureView(&dst_view),
                    },
                ],
            });

            let mip_bind_group = Self::make_mip_buffer(
                mip_level,
                max_mip_levels,
                dst_size.width,
                dst_size.height,
                sampling_type,
                &mip_buffer_bind_group_layout,
                device,
            );

            // Each mip level gets its own encoder and submission to avoid
            // Windows/DX12 TDR from overly large single submissions.
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                    label: Some("PBR IBL Specular Mip Mapping task"),
                    ..Default::default()
                });

                debug!(
                    "Generating PBR IBL Specular (LoD = {} / Roughness = {:.1}%) ...",
                    mip_level,
                    if max_mip_levels > 1 {
                        (mip_level as f32 / (max_mip_levels - 1) as f32) * 100.0
                    } else {
                        0.0
                    }
                );
                let current_mip_width = (dst_size.width >> mip_level).max(1);
                let current_mip_height = (dst_size.height >> mip_level).max(1);
                // Calculate workgroup count based on current mip level dimensions
                // Using 8x8 workgroups for better occupancy
                let workgroup_size = 8u32;
                let workgroups_x = current_mip_width.div_ceil(workgroup_size);
                let workgroups_y = current_mip_height.div_ceil(workgroup_size);
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bind_group, &[]);
                pass.set_bind_group(1, &mip_bind_group, &[]);
                pass.dispatch_workgroups(workgroups_x, workgroups_y, 6);
            }
            queue.submit([encoder.finish()]);
            poll_wait(device, &format!("IBL Specular Mip Level {mip_level}"))
                .map_err(|_| format!("IBL specular mip level {mip_level} failed"))?;
        }

        Ok(dst_texture)
    }

    fn make_mip_buffer(
        mip_level: u32,
        max_mip_level: u32,
        base_width: u32,
        base_height: u32,
        sampling_type: &SamplingType,
        mip_buffer_bind_group_layout: &BindGroupLayout,
        device: &Device,
    ) -> BindGroup {
        let current_mip_width = (base_width >> mip_level).max(1);
        let current_mip_height = (base_height >> mip_level).max(1);

        let buffer = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("Mip Buffer"),
            contents: &[
                mip_level.to_le_bytes(),
                max_mip_level.to_le_bytes(),
                sampling_type.to_le_bytes(),
                current_mip_width.to_le_bytes(),
                current_mip_height.to_le_bytes(),
            ]
            .concat(),
            usage: BufferUsages::UNIFORM,
        });

        device.create_bind_group(&BindGroupDescriptor {
            label: Some("Mip Buffer Bind Group"),
            layout: mip_buffer_bind_group_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: BindingResource::Buffer(buffer.as_entire_buffer_binding()),
            }],
        })
    }

    /// Serializes [`GeneratedSkyParameters`] into the 256-byte layout of the
    /// WGSL `SkyParams` uniform used by the generated-sky shaders.
    ///
    /// `environment_mode` is `1` for dynamic generated skies, whose specular
    /// cube holds only the static star field. The cloud clock is baked at
    /// still; use [`Self::make_sky_parameters_data_with_cloud_drift`] for a
    /// moving deck.
    pub(crate) fn make_sky_parameters_data_with_mode(
        params: &GeneratedSkyParameters,
        environment_mode: f32,
    ) -> [u8; 256] {
        Self::make_sky_parameters_data_with_cloud_drift(params, environment_mode, [0.0; 2])
    }

    /// Serializes [`GeneratedSkyParameters`] with a scrolling cloud deck.
    pub(crate) fn make_sky_parameters_data_with_cloud_drift(
        params: &GeneratedSkyParameters,
        environment_mode: f32,
        cloud_drift: [f32; 2],
    ) -> [u8; 256] {
        let mut data = [0u8; 256];
        let mut offset = 0usize;

        let mut wf = |f: f32| {
            data[offset..offset + 4].copy_from_slice(&f.to_le_bytes());
            offset += 4;
        };

        let sun_dir = params.sun_direction();

        // Row 0: sun_direction (vec3) + _pad
        wf(sun_dir[0]);
        wf(sun_dir[1]);
        wf(sun_dir[2]);
        wf(0.0);
        // Row 1: 4 × f32
        wf(params.sun_angular_radius);
        wf(params.sun_intensity);
        wf(params.moon_angular_radius);
        wf(params.moon_intensity);
        // Row 2: 4 × f32
        wf(params.star_intensity);
        wf(params.star_density);
        wf(params.exposure);
        wf(environment_mode);
        // Row 3: ground_albedo (vec3) + _pad
        wf(params.ground_albedo[0]);
        wf(params.ground_albedo[1]);
        wf(params.ground_albedo[2]);
        wf(0.0);
        // Rows 4-10: palette (7 × vec3 + pad each)
        for c in [
            &params.palette.day_zenith,
            &params.palette.day_horizon,
            &params.palette.night_zenith,
            &params.palette.night_horizon,
            &params.palette.twilight,
            &params.palette.sun_color,
            &params.palette.moon_color,
        ] {
            wf(c[0]);
            wf(c[1]);
            wf(c[2]);
            wf(0.0);
        }
        // Row 11: cloud coverage, softness, density, scale
        wf(params.clouds.coverage);
        wf(params.clouds.softness);
        wf(params.clouds.density);
        wf(params.clouds.scale);
        // Row 12: cloud altitude, offset x/y, detail
        wf(params.clouds.altitude);
        wf(params.clouds.offset[0]);
        wf(params.clouds.offset[1]);
        wf(params.clouds.detail);
        // Row 13: cloud lit colour + direct sun strength
        wf(params.clouds.lit_color[0]);
        wf(params.clouds.lit_color[1]);
        wf(params.clouds.lit_color[2]);
        wf(params.clouds.sun_strength);
        // Row 14: cloud shadow colour + pad
        wf(params.clouds.shadow_color[0]);
        wf(params.clouds.shadow_color[1]);
        wf(params.clouds.shadow_color[2]);
        wf(0.0);
        // Row 15: cloud drift x/y (noise cells) + padding
        wf(cloud_drift[0]);
        wf(cloud_drift[1]);
        wf(0.0);
        wf(0.0);

        debug_assert_eq!(offset, 256);
        data
    }

    /// Serializes `params` into the 256-byte `SkyParams` uniform buffer for static skies.
    pub fn make_sky_parameters_buffer(
        params: &GeneratedSkyParameters,
        device: &Device,
    ) -> wgpu::Buffer {
        Self::make_sky_parameters_buffer_with_mode(params, 0.0, device)
    }

    pub(crate) fn make_sky_parameters_buffer_with_mode(
        params: &GeneratedSkyParameters,
        environment_mode: f32,
        device: &Device,
    ) -> wgpu::Buffer {
        let data = Self::make_sky_parameters_data_with_mode(params, environment_mode);

        device.create_buffer_init(&BufferInitDescriptor {
            label: Some("Sky Parameters"),
            contents: &data[..],
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        })
    }

    fn make_compute_pipeline(
        bind_group_layouts: &[Option<&BindGroupLayout>],
        shader_module_descriptor: ShaderModuleDescriptor,
        shader_entrypoint: &str,
        device: &Device,
    ) -> ComputePipeline {
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts,
            immediate_size: 0,
        });

        let shader = device.create_shader_module(shader_module_descriptor);

        device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("WorldEnvironment Processing Pipeline"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some(shader_entrypoint),
            compilation_options: Default::default(),
            cache: None,
        })
    }

    /// Reads the diffuse and specular IBL textures back into serializable descriptors.
    ///
    /// Both returned descriptors are cube textures carrying the source
    /// dimensions, mip metrics, and pixel data.
    pub fn textures_to_texture_descriptors(
        pbr_ibl_diffuse: &Texture,
        pbr_ibl_specular: &Texture,
        device: &Device,
        queue: &Queue,
    ) -> Result<(TextureDescriptor, TextureDescriptor), WorldEnvironmentError> {
        let ibl_diffuse_data = pbr_ibl_diffuse.read_as_binary(device, queue)?;
        let ibl_diffuse_size = pbr_ibl_diffuse.texture().size();
        let ibl_diffuse_descriptor = TextureDescriptor::Data {
            pixels: ibl_diffuse_data,
            size: TextureSize {
                width: ibl_diffuse_size.width,
                height: ibl_diffuse_size.height,
                depth_or_array_layers: ibl_diffuse_size.depth_or_array_layers,
                base_mip: 0,
                mip_levels: pbr_ibl_diffuse.texture().mip_level_count(),
            },
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            format: pbr_ibl_diffuse.texture().format(),
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::Cube,
            filter_mode: FilterMode::nearest(),
        };

        let ibl_specular_data = pbr_ibl_specular.read_as_binary(device, queue)?;
        let ibl_specular_size = pbr_ibl_specular.texture().size();
        let ibl_specular_descriptor = TextureDescriptor::Data {
            pixels: ibl_specular_data,
            size: TextureSize {
                width: ibl_specular_size.width,
                height: ibl_specular_size.height,
                depth_or_array_layers: ibl_specular_size.depth_or_array_layers,
                base_mip: 0,
                mip_levels: pbr_ibl_specular.texture().mip_level_count(),
            },
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            format: pbr_ibl_specular.texture().format(),

            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::Cube,
            filter_mode: FilterMode::nearest(),
        };

        Ok((ibl_diffuse_descriptor, ibl_specular_descriptor))
    }

    /// Returns the material shader descriptor for the skybox.
    ///
    /// `generated` selects the analytic `sky_color` shader used by generated
    /// skies; `false` selects the cube-texture-sampling skybox shader used by
    /// file- and data-backed environments.
    pub fn make_material_shader_descriptor(generated: bool) -> MaterialShaderDescriptor {
        if generated {
            MaterialShaderDescriptor {
                name: Some(String::from("WorldEnvironment MaterialShader")),
                nodes: WORLD_ENV_ANALYTIC_NODES,
                raw_source: Some(
                    include_str!("wgsl_nodes/world_env_analytic_entrypoints.wgsl").into(),
                ),
                variables: vec![],
                depth_stencil: false,
                vertex_stage_layouts: None,
                cull_mode: None,
                ..Default::default()
            }
        } else {
            MaterialShaderDescriptor {
                name: Some(String::from("WorldEnvironment MaterialShader")),
                nodes: WORLD_ENV_TEXTURE_NODES,
                raw_source: Some(
                    include_str!("wgsl_nodes/world_env_texture_entrypoints.wgsl").into(),
                ),
                variables: vec![],
                depth_stencil: false,
                vertex_stage_layouts: None,
                cull_mode: None,
                ..Default::default()
            }
        }
    }

    fn make_material_shader(
        generated: bool,
        surface_texture_format: Option<TextureFormat>,
        device: &Device,
        queue: &Queue,
    ) -> Result<MaterialShader, Box<dyn Error>> {
        let descriptor = Self::make_material_shader_descriptor(generated);

        MaterialShader::from_descriptor(&descriptor, surface_texture_format, device, queue)
    }

    /// Writes the environment's diffuse and specular textures to the IBL cache.
    ///
    /// The specular mip level count is stored alongside the pixel data so the
    /// cached textures are reconstructed with the same layout on load.
    pub fn write_to_cache(
        &self,
        cache_path: &str,
        device: &Device,
        queue: &Queue,
    ) -> Result<(), WorldEnvironmentError> {
        let ibl_diffuse_data = self.ibl_diffuse.read_as_binary(device, queue)?;
        let ibl_specular_data = self.ibl_specular.read_as_binary(device, queue)?;
        // Store the actual number of mip levels generated for the specular texture.
        // This ensures that when loading from cache, the texture is created with
        // the correct number of mip levels, regardless of the descriptor used for loading.
        let ibl_specular_mip_level_count = self.ibl_specular.texture().mip_level_count();
        debug!(
            "Writing IBL Specular cache with {} mip levels",
            ibl_specular_mip_level_count
        );

        let cache_file = CacheFile {
            ibl_diffuse_data,
            ibl_specular_data,
            ibl_specular_mip_level_count,
        };
        cache_file.to_path(cache_path)
    }

    /// Returns the diffuse irradiance cubemap used for ambient lighting.
    pub fn ibl_diffuse(&self) -> &Texture {
        &self.ibl_diffuse
    }

    /// Returns the specular reflection cubemap with per-roughness mip levels.
    pub fn ibl_specular(&self) -> &Texture {
        &self.ibl_specular
    }

    /// The upper-hemisphere star map used by dynamic generated skies.
    pub fn star_map(&self) -> Option<&Texture> {
        self.star_map.as_ref()
    }

    /// Returns the material shader used to render this environment's skybox.
    pub fn material_shader(&self) -> &MaterialShader {
        &self.material_shader
    }

    /// The `SkyParams` uniform backing the analytic skybox — `Some` for all
    /// `Generated` skies (static generated own one, dynamic ones reuse the
    /// per-frame-updated dynamic-sky parameter buffer).
    pub fn sky_parameters_buffer(&self) -> Option<&wgpu::Buffer> {
        self.sky_params_buffer
            .as_ref()
            .or_else(|| self.dynamic_state.as_ref().map(|s| &s.params_buffer))
    }
}
