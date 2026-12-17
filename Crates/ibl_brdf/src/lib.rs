//! BRDF lookup-table generation for image-based lighting in Ignit.
//!
//! The crate owns [`IblBrdf`], which dispatches a compute shader to produce
//! the split-sum BRDF integration LUT sampled by PBR shaders alongside the
//! specular environment cubemap. Call [`IblBrdf::generate`] once during
//! renderer setup, then keep the resulting [`IblBrdf::texture_ref`] or take
//! ownership with [`IblBrdf::texture`].
//!
//! ```
//! # fn generate_lut(device: &wgpu::Device, queue: &wgpu::Queue) {
//! use ignit_ibl_brdf::IblBrdf;
//!
//! let brdf = IblBrdf::generate(device, queue);
//! let _texture = brdf.texture_ref();
//! # }
//! ```
#![warn(missing_docs)]

use cgmath::Vector2;
use wgpu::{
    AddressMode, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, ComputePassDescriptor, ComputePipeline,
    ComputePipelineDescriptor, Device, Extent3d, FilterMode, MipmapFilterMode,
    PipelineLayoutDescriptor, Queue, SamplerDescriptor, ShaderStages, StorageTextureAccess,
    TextureDescriptor, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor,
    TextureViewDimension, include_wgsl,
};

use ignit_texture::Texture;

/// GPU BRDF lookup-table texture produced and owned by this crate.
#[derive(Debug)]
pub struct IblBrdf {
    texture: Option<Texture>,
}

impl IblBrdf {
    const SIZE: u32 = 512;

    /// Describes the bind group layout expected by the BRDF generation shader.
    ///
    /// Binding 0 is a write-only `Rgba32Float` storage texture view.
    pub fn bind_group_layout_descriptor() -> BindGroupLayoutDescriptor<'static> {
        BindGroupLayoutDescriptor {
            label: Some("IBL BRDF"),
            entries: &[
                // Output
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba32Float,
                        view_dimension: TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        }
    }

    fn create_empty(
        label: Option<&str>,
        size: Vector2<u32>,
        format: TextureFormat,
        usage: TextureUsages,
        device: &Device,
    ) -> Self {
        let texture = device.create_texture(&TextureDescriptor {
            label,
            size: Extent3d {
                width: size.x,
                height: size.y,
                ..Default::default()
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });

        const TEXTURE_VIEW_DIMENSIONS: TextureViewDimension = TextureViewDimension::D2;

        let view = texture.create_view(&TextureViewDescriptor {
            label,
            dimension: Some(TEXTURE_VIEW_DIMENSIONS),
            ..Default::default()
        });

        let sampler = device.create_sampler(&SamplerDescriptor {
            label,
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Nearest,
            min_filter: FilterMode::Nearest,
            mipmap_filter: MipmapFilterMode::Nearest,
            ..Default::default()
        });

        Self {
            texture: Some(Texture::from_existing(
                texture,
                view,
                sampler,
                TEXTURE_VIEW_DIMENSIONS,
            )),
        }
    }

    /// Generates the 512×512 BRDF lookup table and submits the compute pass.
    ///
    /// The returned value owns the resulting `Rgba32Float` texture until it is
    /// taken with [`Self::texture`] or borrowed with [`Self::texture_ref`].
    pub fn generate(device: &Device, queue: &Queue) -> Self {
        let dst_texture = Self::create_empty(
            Some("IBL BRDF DST"),
            Vector2 {
                x: Self::SIZE,
                y: Self::SIZE,
            },
            TextureFormat::Rgba32Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING,
            device,
        );

        // Needed only know for processing.
        // Actual rendering later uses the included View in
        // TextureViewDimension::Cube
        let ibl_brdf_output =
            dst_texture
                .texture_ref()
                .texture()
                .create_view(&TextureViewDescriptor {
                    label: Some("IRL BRDF DST view"),
                    dimension: Some(TextureViewDimension::D2),
                    ..Default::default()
                });

        let bind_group_layout =
            device.create_bind_group_layout(&Self::bind_group_layout_descriptor());
        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Equirectangular"),
            layout: &bind_group_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&ibl_brdf_output),
            }],
        });

        let pipeline = Self::make_pipeline(&bind_group_layout, device);

        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
            label: Some("IBL BRDF"),
            ..Default::default()
        });

        let workgroups = Self::SIZE.div_ceil(16);
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(workgroups, workgroups, 1);

        drop(pass);
        queue.submit([encoder.finish()]);

        dst_texture
    }

    fn make_pipeline(bind_group_layout: &BindGroupLayout, device: &Device) -> ComputePipeline {
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(bind_group_layout)],
            immediate_size: 0,
        });

        let shader = device.create_shader_module(include_wgsl!("./shaders/ibl_brdf.wgsl"));

        device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("IRL BRDF"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        })
    }

    /// Borrows the generated BRDF texture.
    ///
    /// # Panics
    ///
    /// Panics if the texture was already taken with [`Self::texture`].
    pub fn texture_ref(&self) -> &Texture {
        self.texture
            .as_ref()
            .expect("IBL BRDF texture was already taken!")
    }

    /// Takes ownership of the generated BRDF texture.
    ///
    /// # Panics
    ///
    /// Panics if called after the texture has already been taken.
    pub fn texture(mut self) -> Texture {
        self.texture
            .take()
            .expect("IBL BRDF texture was already taken!")
    }
}
