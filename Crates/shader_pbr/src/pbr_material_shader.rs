use cgmath::Vector3;
use ignit_material_shader::{AlphaMode, MaterialShaderDescriptor, RenderQueue, VertexStageLayout};
use ignit_shader_core::VariableType;
use ignit_texture::{BufferDescriptor, FilterMode, TextureDescriptor, TextureSize};
use wgpu::{
    BlendState, Face, SamplerBindingType, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureViewDimension,
};

/// Convenience alias for [`PBRMaterialShaderDescriptor`].
pub type PBRMaterial = PBRMaterialDescriptor;
/// Convenience alias for [`PBRMaterialShaderDescriptor`].
pub type PBRMaterialDescriptor = PBRMaterialShaderDescriptor;

/// A real albedo texture is bound; otherwise use `albedo_factor`.
pub const MATERIAL_TEXTURE_ALBEDO: u32 = 1 << 0;
/// A normal map is bound; otherwise use the interpolated vertex normal.
pub const MATERIAL_TEXTURE_NORMAL: u32 = 1 << 1;
/// A metallic texture is bound; otherwise use 1.0 × `metallic_factor`.
pub const MATERIAL_TEXTURE_METALLIC: u32 = 1 << 2;
/// A roughness texture is bound; otherwise use 1.0 × `roughness_factor`.
pub const MATERIAL_TEXTURE_ROUGHNESS: u32 = 1 << 3;
/// An occlusion texture is bound; otherwise use 1.0.
pub const MATERIAL_TEXTURE_OCCLUSION: u32 = 1 << 4;
/// An emissive texture is bound; otherwise use black.
pub const MATERIAL_TEXTURE_EMISSIVE: u32 = 1 << 5;
/// The metallic texture is a combined metallic-roughness image:
/// G = roughness, B = metallic.
pub const MATERIAL_TEXTURE_METALLIC_ROUGHNESS: u32 = 1 << 6;
/// The combined metallic-roughness image also carries occlusion in R.
pub const MATERIAL_TEXTURE_ORM_OCCLUSION: u32 = 1 << 7;

/// Every separate optional texture is present. The combined ORM bits are
/// opt-in and are not part of this default.
pub const MATERIAL_TEXTURE_ALL: u32 = MATERIAL_TEXTURE_ALBEDO
    | MATERIAL_TEXTURE_NORMAL
    | MATERIAL_TEXTURE_METALLIC
    | MATERIAL_TEXTURE_ROUGHNESS
    | MATERIAL_TEXTURE_OCCLUSION
    | MATERIAL_TEXTURE_EMISSIVE;

/// Deferred lighting fullscreen source, assembled with
/// [`DEFERRED_LIGHTING_NODES`].
pub const DEFERRED_LIGHTING_WGSL: &str = include_str!("wgsl/deferred_lighting.wgsl");

/// Nodes used by the deferred lighting fullscreen pass.
pub const DEFERRED_LIGHTING_NODES: &[&str] = &[
    "camera_uniform",
    "light_struct",
    "light_types",
    "shadow_types",
    "shadow_slot",
    "pbr_data_struct",
    "light_contribution",
    "pi",
    "f0_default",
    "ambient_intensity",
    "fresnel_schlick",
    "fresnel_schlick_roughness",
    "distribution_ggx",
    "schlick_smith_ggx",
    "slope_scaled_bias",
    "spot_bias_scale",
    "sample_shadow_2d_pcf",
    "compute_shadow_for_light",
    "calculate_light_brdf",
    "calculate_ambient_ibl",
    "calculate_light_contribution",
    "cloud_shadow_factor",
    "sample_environment_specular",
    "star_hash",
    "sky_params",
    "sky_color",
    "octahedral_normal",
];

/// The root node names (from the math/engine/PBR libraries) that assemble the
/// full PBR material shader.
pub const PBR_NODES: &[&str] = &[
    // Structs
    "pbr_factors",
    "light_contribution",
    "pbr_data_struct",
    "pbr_bindings",
    "pbr_vertex",
    "pbr_surface",
    "shadow_slot",
    // Math
    "pi",
    "f0_default",
    "ambient_intensity",
    "aces_tone_map",
    "fresnel_schlick",
    "fresnel_schlick_roughness",
    "distribution_ggx",
    "schlick_smith_ggx",
    "slope_scaled_bias",
    // Engine structs / layouts
    "camera_uniform",
    "light_struct",
    "light_types",
    "shadow_types",
    "vertex_data_complex",
    "instance_data",
    "fragment_data",
    // PBR orchestration
    "spot_bias_scale",
    "hdr_tone_map_gamma_correction",
    "sample_normal_from_map",
    "sample_environment_specular",
    "star_hash",
    "sky_params",
    "sky_color",
    "pbr_data",
    "calculate_light_brdf",
    "calculate_ambient_ibl",
    "sample_shadow_2d_pcf",
    "compute_shadow_for_light",
    "calculate_light_contribution",
    "cloud_shadow_factor",
    "octahedral_normal",
];

/// PBR material description that converts into a
/// [`MaterialShaderDescriptor`] with the standard PBR node graph, forward and
/// G-buffer entrypoints, and optional shadow variant.
pub struct PBRMaterialShaderDescriptor {
    // --- General ---
    /// Debug label for the compiled shader and pipelines.
    pub name: Option<String>,
    // --- PBR specific ---
    /// Tangent-space normal map; neutral flat normal when unused.
    pub normal: TextureDescriptor,
    /// Base-color/albedo texture, multiplied by [`albedo_factor`](Self::albedo_factor).
    pub albedo: TextureDescriptor,
    /// Linear RGB base-color factor.
    pub albedo_factor: Vector3<f32>,
    /// Metallic texture. With [`MATERIAL_TEXTURE_METALLIC_ROUGHNESS`] this is
    /// the combined image (G = roughness, B = metallic, optionally R = AO).
    pub metallic: TextureDescriptor,
    /// Metallic factor multiplied with the metallic channel.
    pub metallic_factor: f32,
    /// Separate roughness texture; ignored when the combined ORM bit is set.
    pub roughness: TextureDescriptor,
    /// Roughness factor multiplied with the roughness channel.
    pub roughness_factor: f32,
    /// Separate occlusion texture; ignored when the ORM occlusion bit is set.
    /// Occlusion texture; ignored when the ORM occlusion bit is set.
    pub occlusion: TextureDescriptor,
    /// Emissive color texture.
    pub emissive: TextureDescriptor,
    /// Opaque, alpha-mask, or blended alpha behavior.
    pub alpha_mode: AlphaMode,
    /// Opacity multiplier for blended or masked materials.
    pub alpha_factor: f32,
    /// Bitmask of the textures that are actually present. See
    /// [`MATERIAL_TEXTURE_ALL`] and the individual `MATERIAL_TEXTURE_*` bits.
    pub texture_flags: u32,
    // --- Material specific ---
    /// Configuration base for creating a `MaterialShaderDescriptor`.
    /// If `Some(...)`, its contents are used as the base configuration.
    /// If `None`, a default implementation is used instead.
    ///
    /// The PBR material workflow requires a specific set of variables, which is
    /// not changeable.
    pub custom_material_shader: Option<MaterialShaderDescriptor>,
}

impl Default for PBRMaterialShaderDescriptor {
    fn default() -> Self {
        Self {
            name: Some("Default PBR Material Shader".into()),
            normal: TextureDescriptor::Data {
                pixels: vec![0, 0, 0, 0],
                size: TextureSize {
                    width: 1,
                    height: 1,
                    ..Default::default()
                },
                format: TextureFormat::Rgba8UnormSrgb,
                usages: TextureUsages::all(),

                texture_dimension: TextureDimension::D2,
                texture_view_dimension: TextureViewDimension::D2,
                filter_mode: FilterMode::default(),
            },
            albedo: TextureDescriptor::Data {
                pixels: vec![0, 0, 0, 0],
                size: TextureSize {
                    width: 1,
                    height: 1,
                    ..Default::default()
                },
                format: TextureFormat::Rgba8UnormSrgb,
                usages: TextureUsages::all(),
                texture_dimension: TextureDimension::D2,
                texture_view_dimension: TextureViewDimension::D2,
                filter_mode: FilterMode::default(),
            },
            albedo_factor: Vector3::new(1.0, 1.0, 1.0),
            metallic: TextureDescriptor::Data {
                pixels: vec![0],
                size: TextureSize {
                    width: 1,
                    height: 1,
                    ..Default::default()
                },
                format: TextureFormat::R8Unorm,
                usages: TextureUsages::all(),
                texture_dimension: TextureDimension::D2,
                texture_view_dimension: TextureViewDimension::D2,
                filter_mode: FilterMode::default(),
            },
            metallic_factor: 0.0,
            roughness: TextureDescriptor::Data {
                pixels: vec![0],
                size: TextureSize {
                    width: 1,
                    height: 1,
                    ..Default::default()
                },
                format: TextureFormat::R8Unorm,
                usages: TextureUsages::all(),
                texture_dimension: TextureDimension::D2,
                texture_view_dimension: TextureViewDimension::D2,
                filter_mode: FilterMode::default(),
            },
            roughness_factor: 0.0,
            occlusion: TextureDescriptor::Data {
                pixels: vec![0],
                size: TextureSize {
                    width: 1,
                    height: 1,
                    ..Default::default()
                },
                format: TextureFormat::R8Unorm,
                usages: TextureUsages::all(),
                texture_dimension: TextureDimension::D2,
                texture_view_dimension: TextureViewDimension::D2,
                filter_mode: FilterMode::default(),
            },
            emissive: TextureDescriptor::Data {
                pixels: vec![0],
                size: TextureSize {
                    width: 1,
                    height: 1,
                    ..Default::default()
                },
                format: TextureFormat::R8Unorm,
                usages: TextureUsages::all(),
                texture_dimension: TextureDimension::D2,
                texture_view_dimension: TextureViewDimension::D2,
                filter_mode: FilterMode::default(),
            },
            alpha_mode: AlphaMode::Opaque,
            alpha_factor: 1.0,
            texture_flags: MATERIAL_TEXTURE_ALL,
            custom_material_shader: Default::default(),
        }
    }
}

impl From<PBRMaterialShaderDescriptor> for MaterialShaderDescriptor {
    fn from(val: PBRMaterialShaderDescriptor) -> Self {
        let mut base = match val.custom_material_shader {
            Some(base) => base,
            None => MaterialShaderDescriptor {
                nodes: PBR_NODES,
                raw_source: Some(
                    concat!(
                        include_str!("wgsl/pbr_entrypoints.wgsl"),
                        "\n",
                        include_str!("wgsl/pbr_gbuffer_entrypoints.wgsl"),
                    )
                    .into(),
                ),
                entrypoint_fragment_gbuffer: Some("entrypoint_fragment_gbuffer"),
                shadow_source: Some(include_str!("wgsl/pbr_shadow.wgsl").into()),
                entrypoint_vertex_shadow: Some("entrypoint_vertex_shadow"),
                entrypoint_fragment_shadow: Some("entrypoint_fragment_shadow"),
                vertex_stage_layouts: Some(vec![
                    VertexStageLayout::ComplexVertexData,
                    VertexStageLayout::InstanceData,
                ]),
                cull_mode: Some(Face::Front),
                ..MaterialShaderDescriptor::default()
            },
        };

        base.name = val.name;
        base.alpha_mode = val.alpha_mode;
        base.render_queue = if val.alpha_mode == AlphaMode::Blend {
            RenderQueue::Transparent
        } else {
            RenderQueue::Opaque
        };
        base.blend = if val.alpha_mode == AlphaMode::Blend {
            BlendState::ALPHA_BLENDING
        } else {
            BlendState::REPLACE
        };
        base.depth_write = val.alpha_mode != AlphaMode::Blend;
        base.cast_shadows = val.alpha_mode != AlphaMode::Blend;
        if val.alpha_mode == AlphaMode::Blend {
            // Blended materials stay on the sorted forward path.
            base.entrypoint_fragment_gbuffer = None;
        }
        let alpha_cutoff = val.alpha_mode.cutoff().unwrap_or(0.0);
        base.variables = vec![
            // Normal
            VariableType::Texture {
                descriptor: Box::new(val.normal),
                sample_type: TextureSampleType::Float { filterable: true },
                sampler_binding_type: SamplerBindingType::Filtering,
            },
            // Albedo
            VariableType::Texture {
                descriptor: Box::new(val.albedo),
                sample_type: TextureSampleType::Float { filterable: true },
                sampler_binding_type: SamplerBindingType::Filtering,
            },
            // Metallic
            VariableType::Texture {
                descriptor: Box::new(val.metallic),
                sample_type: TextureSampleType::Float { filterable: true },
                sampler_binding_type: SamplerBindingType::Filtering,
            },
            // Roughness
            VariableType::Texture {
                descriptor: Box::new(val.roughness),
                sample_type: TextureSampleType::Float { filterable: true },
                sampler_binding_type: SamplerBindingType::Filtering,
            },
            // Occlusion
            VariableType::Texture {
                descriptor: Box::new(val.occlusion),
                sample_type: TextureSampleType::Float { filterable: true },
                sampler_binding_type: SamplerBindingType::Filtering,
            },
            // Emissive
            VariableType::Texture {
                descriptor: Box::new(val.emissive),
                sample_type: TextureSampleType::Float { filterable: true },
                sampler_binding_type: SamplerBindingType::Filtering,
            },
            // Factors
            VariableType::Buffer(BufferDescriptor {
                data: [
                    val.albedo_factor.x.to_le_bytes(),
                    val.albedo_factor.y.to_le_bytes(),
                    val.albedo_factor.z.to_le_bytes(),
                    val.metallic_factor.to_le_bytes(),
                    val.roughness_factor.to_le_bytes(),
                    val.alpha_factor.to_le_bytes(),
                    alpha_cutoff.to_le_bytes(),
                    val.texture_flags.to_le_bytes(),
                ]
                .as_flattened()
                .to_vec(),
                ..Default::default()
            }),
        ];

        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn factors(descriptor: PBRMaterialShaderDescriptor) -> MaterialShaderDescriptor {
        descriptor.into()
    }

    fn factor_bytes(descriptor: &MaterialShaderDescriptor) -> &[u8] {
        match descriptor.variables.last().unwrap() {
            VariableType::Buffer(buffer) => &buffer.data,
            other => panic!("expected PBR factor buffer, got {other:?}"),
        }
    }

    #[test]
    fn pbr_factor_buffer_contains_alpha_and_cutoff() {
        let descriptor = factors(PBRMaterialShaderDescriptor::default());
        let bytes = factor_bytes(&descriptor);

        assert_eq!(bytes.len(), 32);
        assert_eq!(f32::from_le_bytes(bytes[20..24].try_into().unwrap()), 1.0);
        assert_eq!(f32::from_le_bytes(bytes[24..28].try_into().unwrap()), 0.0);
        assert_eq!(
            u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            MATERIAL_TEXTURE_ALL
        );
    }

    #[test]
    fn texture_flags_reach_the_factor_buffer() {
        let descriptor = factors(PBRMaterialShaderDescriptor {
            texture_flags: MATERIAL_TEXTURE_ALBEDO | MATERIAL_TEXTURE_NORMAL,
            ..PBRMaterialShaderDescriptor::default()
        });
        let bytes = factor_bytes(&descriptor);

        assert_eq!(
            u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            MATERIAL_TEXTURE_ALBEDO | MATERIAL_TEXTURE_NORMAL
        );
    }

    #[test]
    fn blend_mode_selects_transparent_queue() {
        let descriptor = factors(PBRMaterialShaderDescriptor {
            alpha_mode: AlphaMode::Blend,
            ..PBRMaterialShaderDescriptor::default()
        });

        assert_eq!(descriptor.render_queue, RenderQueue::Transparent);
        assert_eq!(descriptor.blend, BlendState::ALPHA_BLENDING);
        assert!(!descriptor.depth_write);
        assert!(!descriptor.cast_shadows);
        assert!(descriptor.entrypoint_fragment_gbuffer.is_none());
    }

    #[test]
    fn default_pbr_descriptor_has_forward_and_gbuffer_entrypoints() {
        let descriptor = factors(PBRMaterialShaderDescriptor::default());
        let source = descriptor.raw_source.as_deref().unwrap();

        assert_eq!(
            descriptor.entrypoint_fragment_gbuffer,
            Some("entrypoint_fragment_gbuffer")
        );
        assert!(source.contains("entrypoint_fragment"));
        assert!(source.contains("entrypoint_fragment_gbuffer"));
        assert_eq!(
            descriptor.entrypoint_vertex_shadow,
            Some("entrypoint_vertex_shadow")
        );
        assert_eq!(
            descriptor.entrypoint_fragment_shadow,
            Some("entrypoint_fragment_shadow")
        );
        assert!(descriptor.shadow_source.is_some());
    }

    #[test]
    fn mask_mode_keeps_opaque_queue_and_cutoff() {
        let descriptor = factors(PBRMaterialShaderDescriptor {
            alpha_mode: AlphaMode::mask(0.25),
            ..PBRMaterialShaderDescriptor::default()
        });
        let bytes = factor_bytes(&descriptor);

        assert_eq!(descriptor.render_queue, RenderQueue::Opaque);
        assert!(descriptor.depth_write);
        assert!(descriptor.cast_shadows);
        assert!(descriptor.shadow_source.is_some());
        assert_eq!(f32::from_le_bytes(bytes[24..28].try_into().unwrap()), 0.25);
    }
}
