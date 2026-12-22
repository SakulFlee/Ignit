use std::ffi::OsString;

use cgmath::Vector3;
use ignit_material_shader::{AlphaMode, MaterialShaderDescriptor, RenderQueue, VertexStageLayout};
use ignit_shader_core::VariableType;
use ignit_texture::{BufferDescriptor, FilterMode, TextureDescriptor, TextureSize};
use serde::{Deserialize, Serialize};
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
/// Override metallic to a constant factor even while a combined texture is
/// active (the sampled B channel is replaced with 1.0).
pub const MATERIAL_IGNORE_METALLIC_TEXTURE: u32 = 1 << 8;
/// Override roughness to a constant factor even while a combined texture is
/// active (the sampled G channel is replaced with 1.0).
pub const MATERIAL_IGNORE_ROUGHNESS_TEXTURE: u32 = 1 << 9;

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

/// Whether a PBR channel is driven by a value or a texture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PbrChannelMode {
    /// Use the scalar/colour value and ignore the texture channel.
    #[default]
    Value,
    /// Sample a texture (optionally inherited from the imported material).
    Texture,
}

/// Persistent override for a colour channel such as base colour or emissive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PbrColorChannelOverride {
    /// Channel source mode.
    pub mode: PbrChannelMode,
    /// Linear colour value (for base colour, alpha lives in `value[3]`).
    pub value: [f32; 4],
    /// Optional asset-relative texture path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
}

impl Default for PbrColorChannelOverride {
    fn default() -> Self {
        Self {
            mode: PbrChannelMode::Value,
            value: [1.0, 1.0, 1.0, 1.0],
            texture: None,
        }
    }
}

/// Persistent override for a scalar channel such as metallic or roughness.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PbrScalarChannelOverride {
    /// Channel source mode.
    pub mode: PbrChannelMode,
    /// Scalar factor or value.
    pub value: f32,
    /// Optional asset-relative texture path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
}

impl Default for PbrScalarChannelOverride {
    fn default() -> Self {
        Self {
            mode: PbrChannelMode::Value,
            value: 1.0,
            texture: None,
        }
    }
}

/// Persistent override for a pure texture channel such as normal maps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PbrTextureChannelOverride {
    /// Channel source mode.
    pub mode: PbrChannelMode,
    /// Optional asset-relative texture path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
}

impl Default for PbrTextureChannelOverride {
    fn default() -> Self {
        Self {
            mode: PbrChannelMode::Texture,
            texture: None,
        }
    }
}

/// Alpha handling mode for a material override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PbrAlphaMode {
    /// Opaque alpha.
    #[default]
    Opaque,
    /// Alpha-masked with a cutoff.
    Mask,
    /// Alpha-blended transparent rendering.
    Blend,
}

/// Persistent alpha override.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PbrAlphaOverride {
    /// Alpha handling mode.
    pub mode: PbrAlphaMode,
    /// Alpha multiplier.
    pub factor: f32,
    /// Alpha cutoff used by [`PbrAlphaMode::Mask`].
    #[serde(default)]
    pub cutoff: f32,
}

impl Default for PbrAlphaOverride {
    fn default() -> Self {
        Self {
            mode: PbrAlphaMode::Opaque,
            factor: 1.0,
            cutoff: 0.5,
        }
    }
}

/// Sparse per-channel PBR material override stored in the scene document.
///
/// Fields left as `None` inherit the imported glTF material unchanged.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PbrMaterialOverride {
    /// Base colour/alpha override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_color: Option<PbrColorChannelOverride>,
    /// Metallic override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metallic: Option<PbrScalarChannelOverride>,
    /// Roughness override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roughness: Option<PbrScalarChannelOverride>,
    /// Normal-map override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<PbrTextureChannelOverride>,
    /// Occlusion override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occlusion: Option<PbrScalarChannelOverride>,
    /// Emissive override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emissive: Option<PbrColorChannelOverride>,
    /// Alpha override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alpha: Option<PbrAlphaOverride>,
}

impl PbrMaterialOverride {
    /// Whether no channels are overridden.
    pub fn is_empty(&self) -> bool {
        self.base_color.is_none()
            && self.metallic.is_none()
            && self.roughness.is_none()
            && self.normal.is_none()
            && self.occlusion.is_none()
            && self.emissive.is_none()
            && self.alpha.is_none()
    }
}

/// Description of a texture referenced by an inspected PBR material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PbrTextureInfo {
    /// Texture loaded from an asset file.
    File {
        /// Asset-relative path.
        path: String,
        /// Whether the image is sampled as linear data.
        linear: bool,
    },
    /// Texture embedded in the imported glTF data.
    Embedded {
        /// Texture width in pixels.
        width: u32,
        /// Texture height in pixels.
        height: u32,
    },
}

/// Effective baseline view of an imported PBR material.
#[derive(Clone, Debug, PartialEq)]
pub struct PbrMaterialSnapshot {
    /// Material name when present.
    pub name: Option<String>,
    /// Linear base colour and alpha factor.
    pub base_color: [f32; 4],
    /// Base colour texture, when sampled.
    pub base_color_texture: Option<PbrTextureInfo>,
    /// Metallic factor.
    pub metallic: f32,
    /// Metallic texture, when sampled.
    pub metallic_texture: Option<PbrTextureInfo>,
    /// Roughness factor.
    pub roughness: f32,
    /// Roughness texture, when sampled.
    pub roughness_texture: Option<PbrTextureInfo>,
    /// Normal texture, when sampled.
    pub normal_texture: Option<PbrTextureInfo>,
    /// Occlusion value when no texture is sampled.
    pub occlusion: f32,
    /// Occlusion texture, when sampled.
    pub occlusion_texture: Option<PbrTextureInfo>,
    /// Emissive colour when no texture is sampled.
    pub emissive: [f32; 4],
    /// Emissive texture, when sampled.
    pub emissive_texture: Option<PbrTextureInfo>,
    /// Alpha mode.
    pub alpha_mode: PbrAlphaMode,
    /// Alpha factor.
    pub alpha_factor: f32,
    /// Alpha cutoff for masked materials.
    pub alpha_cutoff: f32,
    /// Whether metallic/roughness come from one combined texture.
    pub combined_metallic_roughness: bool,
    /// Whether occlusion comes from the combined metallic/roughness R channel.
    pub orm_occlusion: bool,
}

struct PbrFactorData {
    albedo: [f32; 3],
    metallic: f32,
    roughness: f32,
    alpha_factor: f32,
    alpha_cutoff: f32,
    flags: u32,
}

fn pbr_texture_variables(descriptor: &MaterialShaderDescriptor) -> Option<[TextureDescriptor; 6]> {
    let variable = |index: usize| match descriptor.variables.get(index)? {
        VariableType::Texture { descriptor, .. } => Some((**descriptor).clone()),
        _ => None,
    };
    Some([
        variable(0)?,
        variable(1)?,
        variable(2)?,
        variable(3)?,
        variable(4)?,
        variable(5)?,
    ])
}

fn pbr_factor_data(descriptor: &MaterialShaderDescriptor) -> Option<PbrFactorData> {
    let data = match descriptor.variables.last()? {
        VariableType::Buffer(buffer) => &buffer.data,
        _ => return None,
    };
    if data.len() < 32 {
        return None;
    }
    let read_f32 = |offset: usize| -> Option<f32> {
        Some(f32::from_le_bytes(
            data.get(offset..offset + 4)?.try_into().ok()?,
        ))
    };
    let flags = u32::from_le_bytes(data[28..32].try_into().ok()?);
    Some(PbrFactorData {
        albedo: [read_f32(0)?, read_f32(4)?, read_f32(8)?],
        metallic: read_f32(12)?,
        roughness: read_f32(16)?,
        alpha_factor: read_f32(20)?,
        alpha_cutoff: read_f32(24)?,
        flags,
    })
}

fn texture_info(texture: &TextureDescriptor) -> PbrTextureInfo {
    match texture {
        TextureDescriptor::File { path, .. } => PbrTextureInfo::File {
            path: path.to_string_lossy().into_owned(),
            linear: false,
        },
        TextureDescriptor::FileLinear { path, .. } => PbrTextureInfo::File {
            path: path.to_string_lossy().into_owned(),
            linear: true,
        },
        TextureDescriptor::Data { size, .. } => PbrTextureInfo::Embedded {
            width: size.width,
            height: size.height,
        },
        TextureDescriptor::Compressed { size, .. } => PbrTextureInfo::Embedded {
            width: size.width,
            height: size.height,
        },
        TextureDescriptor::Custom {
            size,
            texture_descriptor,
            ..
        } => PbrTextureInfo::Embedded {
            width: texture_descriptor.size.width.max(size.width),
            height: texture_descriptor.size.height.max(size.height),
        },
    }
}

fn uniform_texture_color(texture: &TextureDescriptor) -> Option<[f32; 4]> {
    let TextureDescriptor::Data {
        pixels,
        size,
        format,
        ..
    } = texture
    else {
        return None;
    };
    if size.width != 1 || size.height != 1 {
        return None;
    }
    match format {
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb if pixels.len() >= 4 => {
            let mut color = [
                pixels[0] as f32 / 255.0,
                pixels[1] as f32 / 255.0,
                pixels[2] as f32 / 255.0,
                pixels[3] as f32 / 255.0,
            ];
            if *format == TextureFormat::Rgba8UnormSrgb {
                for channel in &mut color[..3] {
                    *channel = srgb_to_linear(*channel);
                }
            }
            Some(color)
        }
        TextureFormat::R8Unorm if !pixels.is_empty() => {
            let value = pixels[0] as f32 / 255.0;
            Some([value, value, value, 1.0])
        }
        _ => None,
    }
}

fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn alpha_mode_override(mode: AlphaMode) -> PbrAlphaMode {
    match mode {
        AlphaMode::Opaque => PbrAlphaMode::Opaque,
        AlphaMode::Mask(_) => PbrAlphaMode::Mask,
        AlphaMode::Blend => PbrAlphaMode::Blend,
    }
}

fn alpha_mode_from_override(mode: PbrAlphaMode, cutoff: f32) -> AlphaMode {
    match mode {
        PbrAlphaMode::Opaque => AlphaMode::Opaque,
        PbrAlphaMode::Mask => AlphaMode::mask(cutoff),
        PbrAlphaMode::Blend => AlphaMode::Blend,
    }
}

/// Returns the six raw PBR texture bindings in shader variable order:
/// `[normal, albedo, metallic, roughness, occlusion, emissive]`.
///
/// This mirrors the texture slots inspected by [`inspect_pbr_material`] and is
/// intended for preview tooling that needs embedded pixel data for thumbnails
/// without decoding the source glTF again.
pub fn pbr_texture_descriptors(
    descriptor: &MaterialShaderDescriptor,
) -> Option<[TextureDescriptor; 6]> {
    pbr_texture_variables(descriptor)
}

/// Inspects an imported PBR material descriptor for the model preview panel.
///
/// Returns `None` when the descriptor is not a standard PBR material layout.
pub fn inspect_pbr_material(descriptor: &MaterialShaderDescriptor) -> Option<PbrMaterialSnapshot> {
    let textures = pbr_texture_variables(descriptor)?;
    let factors = pbr_factor_data(descriptor)?;
    let flags = factors.flags;
    let combined_metallic_roughness = flags & MATERIAL_TEXTURE_METALLIC_ROUGHNESS != 0;
    let orm_occlusion = flags & MATERIAL_TEXTURE_ORM_OCCLUSION != 0;
    let base_color_texture =
        (flags & MATERIAL_TEXTURE_ALBEDO != 0).then(|| texture_info(&textures[1]));
    let normal_texture = (flags & MATERIAL_TEXTURE_NORMAL != 0).then(|| texture_info(&textures[0]));
    let ignore_metallic = flags & MATERIAL_IGNORE_METALLIC_TEXTURE != 0;
    let ignore_roughness = flags & MATERIAL_IGNORE_ROUGHNESS_TEXTURE != 0;
    let metallic_texture = if !ignore_metallic
        && (combined_metallic_roughness || flags & MATERIAL_TEXTURE_METALLIC != 0)
    {
        Some(texture_info(&textures[2]))
    } else {
        None
    };
    let roughness_texture = if !ignore_roughness
        && (combined_metallic_roughness || flags & MATERIAL_TEXTURE_ROUGHNESS != 0)
    {
        if combined_metallic_roughness {
            Some(texture_info(&textures[2]))
        } else {
            Some(texture_info(&textures[3]))
        }
    } else {
        None
    };
    let (occlusion, occlusion_texture) = if orm_occlusion {
        (1.0, Some(texture_info(&textures[2])))
    } else if flags & MATERIAL_TEXTURE_OCCLUSION != 0 {
        if let Some(color) = uniform_texture_color(&textures[4]) {
            (color[0], None)
        } else {
            (1.0, Some(texture_info(&textures[4])))
        }
    } else {
        (1.0, None)
    };
    let (emissive, emissive_texture) = if flags & MATERIAL_TEXTURE_EMISSIVE != 0 {
        if let Some(color) = uniform_texture_color(&textures[5]) {
            (color, None)
        } else {
            ([1.0, 1.0, 1.0, 1.0], Some(texture_info(&textures[5])))
        }
    } else {
        ([0.0, 0.0, 0.0, 1.0], None)
    };
    Some(PbrMaterialSnapshot {
        name: descriptor.name.clone(),
        base_color: [
            factors.albedo[0],
            factors.albedo[1],
            factors.albedo[2],
            factors.alpha_factor,
        ],
        base_color_texture,
        metallic: factors.metallic,
        metallic_texture,
        roughness: factors.roughness,
        roughness_texture,
        normal_texture,
        occlusion,
        occlusion_texture,
        emissive,
        emissive_texture,
        alpha_mode: alpha_mode_override(descriptor.alpha_mode),
        alpha_factor: factors.alpha_factor,
        alpha_cutoff: descriptor
            .alpha_mode
            .cutoff()
            .unwrap_or(factors.alpha_cutoff),
        combined_metallic_roughness,
        orm_occlusion,
    })
}

fn file_texture(path: &str, linear: bool) -> TextureDescriptor {
    let usages = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
    let path = OsString::from(path);
    if linear {
        TextureDescriptor::FileLinear { path, usages }
    } else {
        TextureDescriptor::File { path, usages }
    }
}

fn split_combined_texture(
    combined: &TextureDescriptor,
) -> Option<(TextureDescriptor, TextureDescriptor, TextureDescriptor)> {
    let TextureDescriptor::Data {
        pixels,
        size,
        usages,
        format,
        filter_mode,
        ..
    } = combined
    else {
        return None;
    };
    let channels = match format {
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => 4,
        _ => return None,
    };
    let width = size.width;
    let height = size.height;
    let base_len = width as usize * height as usize * channels;
    if pixels.len() < base_len {
        return None;
    }
    let single = |channel: usize| {
        let mut data = Vec::with_capacity(width as usize * height as usize);
        for pixel in pixels[..base_len].chunks_exact(channels) {
            data.push(pixel[channel]);
        }
        TextureDescriptor::Data {
            pixels: data,
            size: TextureSize {
                width,
                height,
                depth_or_array_layers: 1,
                base_mip: 0,
                mip_levels: 1,
            },
            usages: *usages,
            format: TextureFormat::R8Unorm,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: *filter_mode,
        }
    };
    Some((single(2), single(1), single(0)))
}

/// Applies a sparse override to an imported material descriptor while keeping
/// untouched imported textures and factors intact.
pub fn apply_pbr_material_override(
    original: &MaterialShaderDescriptor,
    override_: &PbrMaterialOverride,
) -> MaterialShaderDescriptor {
    if override_.is_empty() {
        return original.clone();
    }
    let Some(textures) = pbr_texture_variables(original) else {
        return original.clone();
    };
    let Some(factors) = pbr_factor_data(original) else {
        return original.clone();
    };
    let [normal, albedo, metallic, roughness, occlusion, emissive] = textures;
    let mut pbr = PBRMaterialShaderDescriptor {
        name: original.name.clone(),
        normal,
        albedo,
        albedo_factor: Vector3::new(factors.albedo[0], factors.albedo[1], factors.albedo[2]),
        metallic,
        metallic_factor: factors.metallic,
        roughness,
        roughness_factor: factors.roughness,
        occlusion,
        emissive,
        alpha_mode: original.alpha_mode,
        alpha_factor: factors.alpha_factor,
        texture_flags: factors.flags,
        custom_material_shader: None,
    };

    // A per-channel metallic/roughness file replacement cannot share the
    // imported combined G/B texture. Split its base mip into independent
    // single-channel textures before applying file replacements.
    let needs_split = (override_.metallic.as_ref().is_some_and(|channel| {
        channel.mode == PbrChannelMode::Texture && channel.texture.is_some()
    }) || override_.roughness.as_ref().is_some_and(|channel| {
        channel.mode == PbrChannelMode::Texture && channel.texture.is_some()
    })) && pbr.texture_flags & MATERIAL_TEXTURE_METALLIC_ROUGHNESS != 0;
    if needs_split
        && let Some((metal_texture, rough_texture, occlusion_texture)) =
            split_combined_texture(&pbr.metallic)
    {
        let had_orm = pbr.texture_flags & MATERIAL_TEXTURE_ORM_OCCLUSION != 0;
        pbr.texture_flags &= !(MATERIAL_TEXTURE_METALLIC_ROUGHNESS
            | MATERIAL_TEXTURE_ORM_OCCLUSION
            | MATERIAL_TEXTURE_METALLIC
            | MATERIAL_TEXTURE_ROUGHNESS
            | MATERIAL_TEXTURE_OCCLUSION);
        pbr.metallic = metal_texture;
        pbr.roughness = rough_texture;
        pbr.texture_flags |= MATERIAL_TEXTURE_METALLIC | MATERIAL_TEXTURE_ROUGHNESS;
        if had_orm {
            pbr.occlusion = occlusion_texture;
            pbr.texture_flags |= MATERIAL_TEXTURE_OCCLUSION;
        }
    }

    if let Some(channel) = &override_.base_color {
        pbr.albedo_factor = Vector3::new(channel.value[0], channel.value[1], channel.value[2]);
        pbr.alpha_factor = channel.value[3];
        match channel.mode {
            PbrChannelMode::Value => {
                pbr.texture_flags &= !MATERIAL_TEXTURE_ALBEDO;
            }
            PbrChannelMode::Texture => {
                pbr.texture_flags |= MATERIAL_TEXTURE_ALBEDO;
                if let Some(path) = &channel.texture {
                    pbr.albedo = file_texture(path, false);
                }
            }
        }
    }
    if let Some(channel) = &override_.metallic {
        pbr.metallic_factor = channel.value.clamp(0.0, 1.0);
        match channel.mode {
            PbrChannelMode::Value => {
                pbr.texture_flags |= MATERIAL_IGNORE_METALLIC_TEXTURE;
            }
            PbrChannelMode::Texture => {
                pbr.texture_flags &= !MATERIAL_IGNORE_METALLIC_TEXTURE;
                if let Some(path) = &channel.texture {
                    pbr.metallic = file_texture(path, true);
                    pbr.texture_flags |= MATERIAL_TEXTURE_METALLIC;
                }
            }
        }
    }
    if let Some(channel) = &override_.roughness {
        pbr.roughness_factor = channel.value.clamp(0.0, 1.0);
        match channel.mode {
            PbrChannelMode::Value => {
                pbr.texture_flags |= MATERIAL_IGNORE_ROUGHNESS_TEXTURE;
            }
            PbrChannelMode::Texture => {
                pbr.texture_flags &= !MATERIAL_IGNORE_ROUGHNESS_TEXTURE;
                if let Some(path) = &channel.texture {
                    pbr.roughness = file_texture(path, true);
                    pbr.texture_flags |= MATERIAL_TEXTURE_ROUGHNESS;
                }
            }
        }
    }
    if let Some(channel) = &override_.normal {
        match channel.mode {
            PbrChannelMode::Value => {
                pbr.texture_flags &= !MATERIAL_TEXTURE_NORMAL;
            }
            PbrChannelMode::Texture => {
                if let Some(path) = &channel.texture {
                    pbr.normal = file_texture(path, true);
                    pbr.texture_flags |= MATERIAL_TEXTURE_NORMAL;
                }
            }
        }
    }
    if let Some(channel) = &override_.occlusion {
        match channel.mode {
            PbrChannelMode::Value => {
                pbr.texture_flags &= !(MATERIAL_TEXTURE_ORM_OCCLUSION | MATERIAL_TEXTURE_OCCLUSION);
                pbr.occlusion = TextureDescriptor::uniform_luma_value(channel.value as f64);
                pbr.texture_flags |= MATERIAL_TEXTURE_OCCLUSION;
            }
            PbrChannelMode::Texture => {
                if let Some(path) = &channel.texture {
                    pbr.texture_flags &= !MATERIAL_TEXTURE_ORM_OCCLUSION;
                    pbr.occlusion = file_texture(path, true);
                    pbr.texture_flags |= MATERIAL_TEXTURE_OCCLUSION;
                }
            }
        }
    }
    if let Some(channel) = &override_.emissive {
        match channel.mode {
            PbrChannelMode::Value => {
                pbr.emissive = TextureDescriptor::uniform_rgba_value(
                    channel.value[0] as f64,
                    channel.value[1] as f64,
                    channel.value[2] as f64,
                    1.0,
                    false,
                );
                pbr.texture_flags |= MATERIAL_TEXTURE_EMISSIVE;
            }
            PbrChannelMode::Texture => {
                if let Some(path) = &channel.texture {
                    pbr.emissive = file_texture(path, false);
                    pbr.texture_flags |= MATERIAL_TEXTURE_EMISSIVE;
                }
            }
        }
    }
    if let Some(alpha) = &override_.alpha {
        pbr.alpha_mode = alpha_mode_from_override(alpha.mode, alpha.cutoff);
        pbr.alpha_factor = alpha.factor.clamp(0.0, 1.0);
    }
    pbr.into()
}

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
    fn textured_pbr_descriptor() -> MaterialShaderDescriptor {
        let combined = TextureDescriptor::Data {
            pixels: vec![
                128, 64, 32, 255, 200, 128, 255, 255, 64, 32, 16, 255, 255, 200, 128, 255,
            ],
            size: TextureSize {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
                base_mip: 0,
                mip_levels: 1,
            },
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            format: TextureFormat::Rgba8Unorm,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::linear(),
        };
        PBRMaterialShaderDescriptor {
            name: Some("Textured".into()),
            normal: TextureDescriptor::uniform_rgba_value(0.5, 0.5, 1.0, 1.0, false),
            albedo: TextureDescriptor::uniform_rgba_white(true),
            albedo_factor: Vector3::new(0.8, 0.7, 0.6),
            metallic: combined,
            metallic_factor: 0.5,
            roughness: TextureDescriptor::uniform_rgba_white(false),
            roughness_factor: 0.4,
            occlusion: TextureDescriptor::uniform_rgba_white(false),
            emissive: TextureDescriptor::uniform_rgba_black(false),
            alpha_mode: AlphaMode::Opaque,
            alpha_factor: 1.0,
            texture_flags: MATERIAL_TEXTURE_ALBEDO
                | MATERIAL_TEXTURE_NORMAL
                | MATERIAL_TEXTURE_METALLIC_ROUGHNESS
                | MATERIAL_TEXTURE_ORM_OCCLUSION,
            custom_material_shader: None,
        }
        .into()
    }

    #[test]
    fn pbr_override_preserves_untouched_channels_and_switches_sources() {
        let descriptor = textured_pbr_descriptor();
        let snapshot = inspect_pbr_material(&descriptor).expect("standard PBR layout");
        assert!(snapshot.combined_metallic_roughness);
        assert!(snapshot.orm_occlusion);
        assert!(snapshot.base_color_texture.is_some());
        assert!(snapshot.normal_texture.is_some());

        let value_override = PbrMaterialOverride {
            base_color: Some(PbrColorChannelOverride {
                mode: PbrChannelMode::Value,
                value: [1.0, 0.0, 0.0, 1.0],
                texture: None,
            }),
            metallic: Some(PbrScalarChannelOverride {
                mode: PbrChannelMode::Value,
                value: 0.25,
                texture: None,
            }),
            roughness: Some(PbrScalarChannelOverride {
                mode: PbrChannelMode::Value,
                value: 0.75,
                texture: None,
            }),
            ..Default::default()
        };
        let patched = apply_pbr_material_override(&descriptor, &value_override);
        let snapshot = inspect_pbr_material(&patched).expect("patched PBR layout");
        assert_eq!(snapshot.base_color_texture, None);
        assert_eq!(snapshot.base_color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(snapshot.metallic_texture, None);
        assert_eq!(snapshot.roughness_texture, None);
        assert!((snapshot.metallic - 0.25).abs() < 1.0e-5);
        assert!((snapshot.roughness - 0.75).abs() < 1.0e-5);
        assert!(snapshot.normal_texture.is_some());
        let factors = pbr_factor_data(&patched).expect("factors");
        assert!(factors.flags & MATERIAL_IGNORE_METALLIC_TEXTURE != 0);
        assert!(factors.flags & MATERIAL_IGNORE_ROUGHNESS_TEXTURE != 0);
        assert!(factors.flags & MATERIAL_TEXTURE_NORMAL != 0);

        let texture_override = PbrMaterialOverride {
            base_color: Some(PbrColorChannelOverride {
                mode: PbrChannelMode::Texture,
                value: [1.0, 1.0, 1.0, 1.0],
                texture: Some("Textures/custom_albedo.png".into()),
            }),
            metallic: Some(PbrScalarChannelOverride {
                mode: PbrChannelMode::Texture,
                value: 1.0,
                texture: Some("Textures/custom_metallic.png".into()),
            }),
            occlusion: Some(PbrScalarChannelOverride {
                mode: PbrChannelMode::Value,
                value: 0.6,
                texture: None,
            }),
            emissive: Some(PbrColorChannelOverride {
                mode: PbrChannelMode::Value,
                value: [0.2, 0.3, 0.4, 1.0],
                texture: None,
            }),
            alpha: Some(PbrAlphaOverride {
                mode: PbrAlphaMode::Mask,
                factor: 0.8,
                cutoff: 0.35,
            }),
            ..Default::default()
        };
        let patched = apply_pbr_material_override(&descriptor, &texture_override);
        let snapshot = inspect_pbr_material(&patched).expect("patched PBR layout");
        assert!(matches!(
            snapshot.base_color_texture,
            Some(PbrTextureInfo::File { .. })
        ));
        assert!(!snapshot.combined_metallic_roughness);
        assert!(matches!(
            snapshot.metallic_texture,
            Some(PbrTextureInfo::File { ref path, .. }) if path.contains("custom_metallic")
        ));
        assert!(snapshot.roughness_texture.is_some());
        assert!((snapshot.occlusion - 0.6).abs() < 0.01);
        assert_eq!(snapshot.occlusion_texture, None);
        assert!((snapshot.emissive[0] - 0.2 * 255.0 / 255.0).abs() < 0.02);
        assert_eq!(snapshot.alpha_mode, PbrAlphaMode::Mask);
        assert!((snapshot.alpha_cutoff - 0.35).abs() < 1.0e-5);
    }
}
