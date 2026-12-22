//! Headless model and material inspection for the editor preview window.

use std::collections::HashMap;

use cgmath::{InnerSpace, Matrix4, SquareMatrix, Vector2, Vector3};
use ignit_animation::{AnimationClip, Skeleton};
use ignit_importer_gltf::{GltfImport, GltfImportTask, GltfImporter};
use ignit_material_shader::MaterialShaderDescriptor;
use ignit_math::Transform;
use ignit_model::ModelDescriptor;
use ignit_procgeo::scene::TransformDef;
use ignit_shader_pbr::{
    PbrMaterialSnapshot, PbrTextureInfo, inspect_pbr_material, pbr_texture_descriptors,
};
use ignit_texture::TextureDescriptor;
use wgpu::TextureFormat;

/// One imported mesh part in a model asset.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelPreviewPart {
    /// Imported mesh label.
    pub label: String,
    /// Unique vertices in the mesh.
    pub vertex_count: usize,
    /// Triangles in the mesh.
    pub triangle_count: usize,
    /// Number of material slots.
    pub material_count: usize,
    /// Local-space minimum corner.
    pub bounds_min: [f32; 3],
    /// Local-space maximum corner.
    pub bounds_max: [f32; 3],
}

/// Downscaled RGBA8 thumbnail of an embedded material texture.
///
/// The model preview panel displays these for inherited glTF textures, whose
/// pixels exist only inside the imported material descriptor rather than as a
/// file under `Textures/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedTexturePreview {
    /// Thumbnail width in pixels.
    pub width: u32,
    /// Thumbnail height in pixels.
    pub height: u32,
    /// Tightly packed RGBA8 pixels, `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

/// One material slot reported by the importer.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialPreview {
    /// Imported model descriptor index.
    pub part: usize,
    /// Slot index in the imported part's material list.
    pub slot: usize,
    /// Material name when the shader descriptor provides one.
    pub name: Option<String>,
    /// Effective imported PBR channel values and texture bindings.
    pub pbr: Option<PbrMaterialSnapshot>,
    /// Embedded thumbnail previews keyed by channel name (`base_color`,
    /// `metallic`, `roughness`, `normal`, `occlusion`, `emissive`).
    pub embedded_textures: HashMap<String, EmbeddedTexturePreview>,
}

/// Inspectable summary of a glTF asset for the model preview panel.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelPreviewData {
    /// Asset path relative to the file-manager root.
    pub path: String,
    /// Imported mesh parts.
    pub parts: Vec<ModelPreviewPart>,
    /// Unique vertices summed over imported parts.
    pub vertex_count: usize,
    /// Triangles summed over imported parts.
    pub triangle_count: usize,
    /// Material slots referenced by the imported parts.
    pub materials: Vec<MaterialPreview>,
    /// World-space minimum over all imported instances.
    pub bounds_min: [f32; 3],
    /// World-space maximum over all imported instances.
    pub bounds_max: [f32; 3],
    /// Non-fatal import errors.
    pub errors: Vec<String>,
}

impl ModelPreviewData {
    /// Builds a preview summary from already-imported model descriptors.
    pub fn from_descriptors(
        path: impl Into<String>,
        descriptors: &[ModelDescriptor],
        errors: Vec<String>,
    ) -> Self {
        let mut parts = Vec::with_capacity(descriptors.len());
        let mut materials = Vec::new();
        let mut vertex_count = 0;
        let mut triangle_count = 0;
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for (part_index, descriptor) in descriptors.iter().enumerate() {
            let (local_min, local_max) = mesh_bounds(descriptor);
            let transform = descriptor
                .transforms
                .values()
                .next()
                .copied()
                .unwrap_or_else(Transform::identity);
            for corner in corners(local_min, local_max) {
                let world =
                    transform.position + transform.rotation * scaled(corner, transform.scale);
                for axis in 0..3 {
                    min[axis] = min[axis].min(world[axis]);
                    max[axis] = max[axis].max(world[axis]);
                }
            }
            let vertices = descriptor.mesh.vertices.len();
            let triangles = descriptor.mesh.indices.len() / 3;
            vertex_count += vertices;
            triangle_count += triangles;
            parts.push(ModelPreviewPart {
                label: descriptor.label.clone(),
                vertex_count: vertices,
                triangle_count: triangles,
                material_count: descriptor.materials.len(),
                bounds_min: [local_min.x, local_min.y, local_min.z],
                bounds_max: [local_max.x, local_max.y, local_max.z],
            });
            for (slot, material) in descriptor.materials.iter().enumerate() {
                materials.push(inspect_material_preview(part_index, slot, material));
            }
        }
        if !min[0].is_finite() {
            min = [0.0; 3];
            max = [0.0; 3];
        }
        Self {
            path: path.into(),
            parts,
            vertex_count,
            triangle_count,
            materials,
            bounds_min: min,
            bounds_max: max,
            errors,
        }
    }

    /// Returns the asset bounds size as `[x, y, z]`.
    pub fn size(&self) -> [f32; 3] {
        [
            (self.bounds_max[0] - self.bounds_min[0]).abs(),
            (self.bounds_max[1] - self.bounds_min[1]).abs(),
            (self.bounds_max[2] - self.bounds_min[2]).abs(),
        ]
    }

    /// Suggests an import-adjustment transform that uniformly scales the asset
    /// to `target_extent` units, centres it on X/Z, and rests it on `Y = 0`.
    ///
    /// This provides the default non-destructive import-size and
    /// location-offset correction stored in `SceneModel::import_adjustments`
    /// by the model preview window without rewriting the glTF file.
    pub fn suggested_transform(&self, target_extent: f32) -> TransformDef {
        let size = self.size();
        let extent = size[0].max(size[1]).max(size[2]).max(1.0e-6);
        let scale = if target_extent > 0.0 {
            target_extent / extent
        } else {
            1.0
        };
        let center_x = (self.bounds_min[0] + self.bounds_max[0]) * 0.5;
        let center_z = (self.bounds_min[2] + self.bounds_max[2]) * 0.5;
        TransformDef {
            position: [
                -center_x * scale,
                -self.bounds_min[1] * scale,
                -center_z * scale,
            ],
            rotation: [1.0, 0.0, 0.0, 0.0],
            scale: [scale, scale, scale],
        }
    }
}

/// Inspects one material shader descriptor for the preview panel.
///
/// This is shared by imported glTF material slots and procedural scene entity
/// materials so both expose the same PBR snapshot and embedded thumbnails.
pub fn inspect_material_preview(
    part: usize,
    slot: usize,
    material: &MaterialShaderDescriptor,
) -> MaterialPreview {
    let pbr = inspect_pbr_material(material);
    let mut embedded_textures = HashMap::new();
    if let (Some(snapshot), Some(textures)) = (&pbr, pbr_texture_descriptors(material)) {
        let mut add = |channel: &str, info: Option<&PbrTextureInfo>, index: usize| {
            if matches!(info, Some(PbrTextureInfo::Embedded { .. }))
                && let Some(preview) = embedded_texture_preview(&textures[index])
            {
                embedded_textures.insert(channel.to_string(), preview);
            }
        };
        add("base_color", snapshot.base_color_texture.as_ref(), 1);
        add("normal", snapshot.normal_texture.as_ref(), 0);
        add("metallic", snapshot.metallic_texture.as_ref(), 2);
        add(
            "roughness",
            snapshot.roughness_texture.as_ref(),
            if snapshot.combined_metallic_roughness {
                2
            } else {
                3
            },
        );
        add(
            "occlusion",
            snapshot.occlusion_texture.as_ref(),
            if snapshot.orm_occlusion { 2 } else { 4 },
        );
        add("emissive", snapshot.emissive_texture.as_ref(), 5);
    }
    MaterialPreview {
        part,
        slot,
        name: material.name.clone(),
        pbr,
        embedded_textures,
    }
}

/// Maximum edge length of embedded material thumbnails.
const EMBEDDED_THUMBNAIL_SIZE: u32 = 256;

/// Converts an embedded texture descriptor into a small RGBA8 thumbnail.
fn embedded_texture_preview(texture: &TextureDescriptor) -> Option<EmbeddedTexturePreview> {
    let TextureDescriptor::Data {
        pixels,
        size,
        format,
        ..
    } = texture
    else {
        return None;
    };
    let width = size.width;
    let height = size.height;
    let count = width as usize * height as usize;
    if width == 0 || height == 0 || count == 0 {
        return None;
    }
    let rgba = normalize_rgba8(pixels, count, *format)?;
    let max_edge = width.max(height);
    if max_edge <= EMBEDDED_THUMBNAIL_SIZE {
        return Some(EmbeddedTexturePreview {
            width,
            height,
            pixels: rgba,
        });
    }
    let scale = EMBEDDED_THUMBNAIL_SIZE as f32 / max_edge as f32;
    let out_width = ((width as f32 * scale).round() as u32).clamp(1, width);
    let out_height = ((height as f32 * scale).round() as u32).clamp(1, height);
    let mut out = Vec::with_capacity(out_width as usize * out_height as usize * 4);
    for y in 0..out_height {
        let sy =
            (((y as f32 + 0.5) * height as f32 / out_height as f32).floor() as u32).min(height - 1);
        for x in 0..out_width {
            let sx = (((x as f32 + 0.5) * width as f32 / out_width as f32).floor() as u32)
                .min(width - 1);
            let offset = (sy as usize * width as usize + sx as usize) * 4;
            out.extend_from_slice(&rgba[offset..offset + 4]);
        }
    }
    Some(EmbeddedTexturePreview {
        width: out_width,
        height: out_height,
        pixels: out,
    })
}

fn normalize_rgba8(pixels: &[u8], pixel_count: usize, format: TextureFormat) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(pixel_count * 4);
    match format {
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => {
            let needed = pixel_count * 4;
            if pixels.len() < needed {
                return None;
            }
            out.extend_from_slice(&pixels[..needed]);
        }
        TextureFormat::R8Unorm => {
            if pixels.len() < pixel_count {
                return None;
            }
            for &value in &pixels[..pixel_count] {
                out.extend_from_slice(&[value, value, value, 255]);
            }
        }
        TextureFormat::Rg8Unorm => {
            let needed = pixel_count * 2;
            if pixels.len() < needed {
                return None;
            }
            for chunk in pixels[..needed].as_chunks::<2>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], 255, 255]);
            }
        }
        TextureFormat::R16Unorm => {
            let needed = pixel_count * 2;
            if pixels.len() < needed {
                return None;
            }
            for chunk in pixels[..needed].as_chunks::<2>().0 {
                let value = (u16::from_le_bytes([chunk[0], chunk[1]]) / 257) as u8;
                out.extend_from_slice(&[value, value, value, 255]);
            }
        }
        TextureFormat::Rgba16Unorm => {
            let needed = pixel_count * 8;
            if pixels.len() < needed {
                return None;
            }
            for chunk in pixels[..needed].as_chunks::<8>().0 {
                for channel in 0..4 {
                    let value = (u16::from_le_bytes([chunk[channel * 2], chunk[channel * 2 + 1]])
                        / 257) as u8;
                    out.push(value);
                }
            }
        }
        TextureFormat::Rgba32Float => {
            let needed = pixel_count * 16;
            if pixels.len() < needed {
                return None;
            }
            for chunk in pixels[..needed].as_chunks::<16>().0 {
                for channel in 0..4 {
                    let value =
                        f32::from_le_bytes(chunk[channel * 4..channel * 4 + 4].try_into().ok()?);
                    out.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

/// Whether a logical asset path exists through the global asset API.
///
/// The file manager handles desktop, Android, iOS, and manifest-backed web
/// asset sources instead of reading the host filesystem directly.
fn model_path_exists(path: &str) -> bool {
    ignit_file_manager::FileManager::global().is_ok_and(|manager| manager.asset_exists(path))
}

/// Imports a glTF asset and returns a model-preview summary.
///
/// Missing files, decoder errors, and results without usable geometry are
/// reported as errors instead of returning an empty preview.
pub fn inspect_model(path: impl Into<String>) -> Result<ModelPreviewData, String> {
    let path = path.into();
    if path.trim().is_empty() {
        return Err("model path is empty".to_string());
    }
    if !model_path_exists(&path) {
        return Err(format!("model file not found: {path}"));
    }
    let result = GltfImporter::import(GltfImportTask {
        file: path.clone(),
        import: GltfImport::WholeFile,
    });
    let errors = result
        .errors
        .iter()
        .map(|error| error.to_string())
        .collect::<Vec<_>>();
    if result.models.is_empty() {
        return Err(if errors.is_empty() {
            format!("model contains no meshes: {path}")
        } else {
            errors.join("; ")
        });
    }
    if !result
        .models
        .iter()
        .any(|model| !model.mesh.vertices.is_empty() && !model.mesh.indices.is_empty())
    {
        return Err(if errors.is_empty() {
            format!("model contains no usable geometry: {path}")
        } else {
            errors.join("; ")
        });
    }
    Ok(ModelPreviewData::from_descriptors(
        path,
        &result.models,
        errors,
    ))
}

fn mesh_bounds(descriptor: &ModelDescriptor) -> (Vector3<f32>, Vector3<f32>) {
    let Some(first) = descriptor.mesh.vertices.first() else {
        return (Vector3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 0.0));
    };
    let mut min = first.position;
    let mut max = first.position;
    for vertex in &descriptor.mesh.vertices[1..] {
        min.x = min.x.min(vertex.position.x);
        min.y = min.y.min(vertex.position.y);
        min.z = min.z.min(vertex.position.z);
        max.x = max.x.max(vertex.position.x);
        max.y = max.y.max(vertex.position.y);
        max.z = max.z.max(vertex.position.z);
    }
    (min, max)
}

fn corners(min: Vector3<f32>, max: Vector3<f32>) -> [Vector3<f32>; 8] {
    [
        Vector3::new(min.x, min.y, min.z),
        Vector3::new(max.x, min.y, min.z),
        Vector3::new(min.x, max.y, min.z),
        Vector3::new(max.x, max.y, min.z),
        Vector3::new(min.x, min.y, max.z),
        Vector3::new(max.x, min.y, max.z),
        Vector3::new(min.x, max.y, max.z),
        Vector3::new(max.x, max.y, max.z),
    ]
}

fn scaled(vector: Vector3<f32>, scale: Vector3<f32>) -> Vector3<f32> {
    Vector3::new(vector.x * scale.x, vector.y * scale.y, vector.z * scale.z)
}

/// Maximum edge length of a model thumbnail rendered from geometry.
pub const MODEL_THUMBNAIL_MAX_SIZE: u32 = 512;

/// Rendered still thumbnail and optional animation metadata for a model asset.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelThumbnail {
    /// Still thumbnail shown when the card is not hovered.
    pub preview: EmbeddedTexturePreview,
    /// Duration of the primary animation clip in seconds, when the asset has one.
    pub animation_duration: Option<f32>,
}

/// Rendered frames for playing a model's primary animation on hover.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelThumbnailAnimation {
    /// Evenly spaced frames covering the clip duration.
    pub frames: Vec<EmbeddedTexturePreview>,
    /// Clip length in seconds.
    pub duration: f32,
}

#[derive(Clone)]
struct ThumbnailTexture {
    preview: EmbeddedTexturePreview,
    srgb: bool,
}

impl ThumbnailTexture {
    fn from_descriptor(descriptor: &TextureDescriptor, srgb: bool) -> Option<Self> {
        Some(Self {
            preview: embedded_texture_preview(descriptor)?,
            srgb,
        })
    }

    fn sample_rgba(&self, uv: Vector2<f32>) -> [f32; 4] {
        let texture = &self.preview;
        let u = uv.x.rem_euclid(1.0);
        let v = uv.y.rem_euclid(1.0);
        let x = ((u * texture.width as f32).floor() as u32).min(texture.width.saturating_sub(1));
        let y = ((v * texture.height as f32).floor() as u32).min(texture.height.saturating_sub(1));
        let offset = ((y * texture.width + x) * 4) as usize;
        let Some(pixels) = texture.pixels.get(offset..offset + 4) else {
            return [1.0, 1.0, 1.0, 1.0];
        };
        let channel = |value: u8| {
            let value = value as f32 / 255.0;
            if self.srgb {
                srgb_channel_to_linear(value)
            } else {
                value
            }
        };
        [
            channel(pixels[0]),
            channel(pixels[1]),
            channel(pixels[2]),
            pixels[3] as f32 / 255.0,
        ]
    }
}

fn srgb_channel_to_linear(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn is_embedded_texture(info: &Option<PbrTextureInfo>) -> bool {
    matches!(info, Some(PbrTextureInfo::Embedded { .. }))
}

#[derive(Clone)]
struct ThumbnailMaterial {
    base_color: [f32; 4],
    base_texture: Option<ThumbnailTexture>,
    normal_texture: Option<ThumbnailTexture>,
    metallic_factor: f32,
    roughness_factor: f32,
    metallic_texture: Option<ThumbnailTexture>,
    roughness_texture: Option<ThumbnailTexture>,
    combined_metallic_roughness: bool,
    occlusion_factor: f32,
    occlusion_texture: Option<ThumbnailTexture>,
    emissive_factor: [f32; 3],
    emissive_texture: Option<ThumbnailTexture>,
}

#[derive(Clone, Copy)]
struct ThumbnailSurface {
    base_color: [f32; 3],
    metallic: f32,
    roughness: f32,
    occlusion: f32,
    emissive: [f32; 3],
    normal: Option<Vector3<f32>>,
}

impl ThumbnailMaterial {
    fn simple() -> Self {
        Self {
            base_color: [0.72, 0.74, 0.78, 1.0],
            base_texture: None,
            normal_texture: None,
            metallic_factor: 0.0,
            roughness_factor: 0.65,
            metallic_texture: None,
            roughness_texture: None,
            combined_metallic_roughness: false,
            occlusion_factor: 1.0,
            occlusion_texture: None,
            emissive_factor: [0.0; 3],
            emissive_texture: None,
        }
    }

    fn from_descriptor(descriptor: &MaterialShaderDescriptor) -> Self {
        let Some(pbr) = inspect_pbr_material(descriptor) else {
            return Self::simple();
        };
        let textures = pbr_texture_descriptors(descriptor);
        let embedded = |index: usize, srgb: bool| {
            textures
                .as_ref()
                .and_then(|textures| ThumbnailTexture::from_descriptor(&textures[index], srgb))
        };
        let base_texture = is_embedded_texture(&pbr.base_color_texture)
            .then(|| embedded(1, true))
            .flatten();
        let normal_texture = is_embedded_texture(&pbr.normal_texture)
            .then(|| embedded(0, false))
            .flatten();
        let metallic_texture = is_embedded_texture(&pbr.metallic_texture)
            .then(|| embedded(2, false))
            .flatten();
        let roughness_texture = is_embedded_texture(&pbr.roughness_texture)
            .then(|| {
                embedded(
                    if pbr.combined_metallic_roughness {
                        2
                    } else {
                        3
                    },
                    false,
                )
            })
            .flatten();
        let occlusion_texture = is_embedded_texture(&pbr.occlusion_texture)
            .then(|| embedded(if pbr.orm_occlusion { 2 } else { 4 }, false))
            .flatten();
        let emissive_texture = is_embedded_texture(&pbr.emissive_texture)
            .then(|| embedded(5, true))
            .flatten();
        let emissive_factor = if pbr.emissive_texture.is_some() && emissive_texture.is_none() {
            [0.0; 3]
        } else {
            [
                pbr.emissive[0].clamp(0.0, 1.0),
                pbr.emissive[1].clamp(0.0, 1.0),
                pbr.emissive[2].clamp(0.0, 1.0),
            ]
        };
        Self {
            base_color: pbr.base_color,
            base_texture,
            normal_texture,
            metallic_factor: pbr.metallic,
            roughness_factor: pbr.roughness,
            metallic_texture,
            roughness_texture,
            combined_metallic_roughness: pbr.combined_metallic_roughness,
            occlusion_factor: pbr.occlusion,
            occlusion_texture,
            emissive_factor,
            emissive_texture,
        }
    }

    fn sample(&self, uv: Vector2<f32>) -> ThumbnailSurface {
        let factor = [
            self.base_color[0].clamp(0.0, 1.0),
            self.base_color[1].clamp(0.0, 1.0),
            self.base_color[2].clamp(0.0, 1.0),
        ];
        let base = self
            .base_texture
            .as_ref()
            .map_or([1.0, 1.0, 1.0, 1.0], |texture| texture.sample_rgba(uv));
        let base_color = [
            base[0] * factor[0],
            base[1] * factor[1],
            base[2] * factor[2],
        ];

        let metallic = match &self.metallic_texture {
            Some(texture) => {
                let sample = texture.sample_rgba(uv);
                let channel = if self.combined_metallic_roughness {
                    sample[2]
                } else {
                    sample[0]
                };
                channel * self.metallic_factor
            }
            None => self.metallic_factor,
        }
        .clamp(0.0, 1.0);
        let roughness = match &self.roughness_texture {
            Some(texture) => {
                let sample = texture.sample_rgba(uv);
                let channel = if self.combined_metallic_roughness {
                    sample[1]
                } else {
                    sample[0]
                };
                channel * self.roughness_factor
            }
            None => self.roughness_factor,
        }
        .clamp(0.04, 1.0);
        let occlusion = match &self.occlusion_texture {
            Some(texture) => texture.sample_rgba(uv)[0] * self.occlusion_factor,
            None => self.occlusion_factor,
        }
        .clamp(0.0, 1.0);
        let emissive = match &self.emissive_texture {
            Some(texture) => {
                let sample = texture.sample_rgba(uv);
                [
                    sample[0] * self.emissive_factor[0],
                    sample[1] * self.emissive_factor[1],
                    sample[2] * self.emissive_factor[2],
                ]
            }
            None => self.emissive_factor,
        };
        let normal = self.normal_texture.as_ref().map(|texture| {
            let sample = texture.sample_rgba(uv);
            Vector3::new(
                sample[0] * 2.0 - 1.0,
                sample[1] * 2.0 - 1.0,
                sample[2] * 2.0 - 1.0,
            )
        });
        ThumbnailSurface {
            base_color,
            metallic,
            roughness,
            occlusion,
            emissive,
            normal,
        }
    }
}

fn normalized_or(vector: Vector3<f32>, fallback: Vector3<f32>) -> Vector3<f32> {
    let length = vector.magnitude();
    if length > 1.0e-6 {
        vector / length
    } else {
        fallback
    }
}

fn thumbnail_environment(reflection_y: f32, roughness: f32) -> [f32; 3] {
    let sky = [0.52, 0.64, 0.84];
    let horizon = [0.28, 0.3, 0.34];
    let ground = [0.07, 0.065, 0.06];
    let blend = |from: [f32; 3], to: [f32; 3], t: f32| {
        [
            from[0] + (to[0] - from[0]) * t,
            from[1] + (to[1] - from[1]) * t,
            from[2] + (to[2] - from[2]) * t,
        ]
    };
    let color = if reflection_y >= 0.0 {
        blend(horizon, sky, reflection_y.sqrt())
    } else {
        blend(horizon, ground, (-reflection_y).sqrt())
    };
    let scale = 1.0 - roughness * 0.35;
    [color[0] * scale, color[1] * scale, color[2] * scale]
}

fn shade_thumbnail_surface(
    surface: &ThumbnailSurface,
    normal: Vector3<f32>,
    view_dir: Vector3<f32>,
    key_dir: Vector3<f32>,
    fill_dir: Vector3<f32>,
) -> [f32; 3] {
    const PI: f32 = std::f32::consts::PI;
    let metallic = surface.metallic;
    let roughness = surface.roughness;
    let alpha = roughness * roughness;
    let alpha2 = alpha * alpha;
    let n_dot_v = normal.dot(view_dir).max(1.0e-4);
    let f0 = [
        0.04 * (1.0 - metallic) + surface.base_color[0] * metallic,
        0.04 * (1.0 - metallic) + surface.base_color[1] * metallic,
        0.04 * (1.0 - metallic) + surface.base_color[2] * metallic,
    ];
    let mut color = surface.emissive;
    let lights = [
        (key_dir, [1.0, 0.96, 0.9], 2.4_f32),
        (fill_dir, [0.55, 0.66, 0.86], 0.35_f32),
    ];
    for (light_dir, light_color, intensity) in lights {
        let n_dot_l = normal.dot(light_dir).max(0.0);
        if n_dot_l <= 0.0 {
            continue;
        }
        let half = normalized_or(light_dir + view_dir, normal);
        let n_dot_h = normal.dot(half).max(0.0);
        let v_dot_h = view_dir.dot(half).max(0.0);
        let denominator = n_dot_h * n_dot_h * (alpha2 - 1.0) + 1.0;
        let distribution = alpha2 / (PI * denominator * denominator + 1.0e-6);
        let k = (roughness + 1.0) * (roughness + 1.0) / 8.0;
        let geometry =
            (n_dot_l / (n_dot_l * (1.0 - k) + k)) * (n_dot_v / (n_dot_v * (1.0 - k) + k));
        let fresnel_power = (1.0 - v_dot_h).max(0.0).powi(5);
        for channel in 0..3 {
            let fresnel = f0[channel] + (1.0 - f0[channel]) * fresnel_power;
            let specular = distribution * geometry * fresnel / (4.0 * n_dot_l * n_dot_v + 1.0e-4);
            let diffuse = (1.0 - metallic) * surface.base_color[channel] / PI;
            color[channel] += (diffuse + specular) * light_color[channel] * intensity * n_dot_l;
        }
    }

    let ao = surface.occlusion;
    let ambient = [0.16, 0.18, 0.22];
    let reflection = -view_dir + normal * (2.0 * normal.dot(view_dir));
    let environment = thumbnail_environment(reflection.y, roughness);
    let fresnel_power = (1.0 - n_dot_v).max(0.0).powi(5);
    for channel in 0..3 {
        let diffuse = surface.base_color[channel] * (1.0 - metallic) * ambient[channel] * ao;
        let fresnel =
            f0[channel] + (f0[channel].max(1.0 - roughness) - f0[channel]) * fresnel_power;
        let specular = environment[channel] * fresnel * ao * (1.0 - roughness * 0.35);
        color[channel] += diffuse + specular;
    }
    color
}

fn aces_channel(value: f32) -> f32 {
    let value = value.max(0.0);
    (value * (2.51 * value + 0.03)) / (value * (2.43 * value + 0.59) + 0.14)
}

fn tone_mapped_srgb_channel(value: f32) -> u8 {
    let value = aces_channel(value).clamp(0.0, 1.0);
    let encoded = if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

fn import_thumbnail_models(path: &str) -> Result<ignit_importer_gltf::GltfImportResult, String> {
    if path.trim().is_empty() {
        return Err("model path is empty".to_string());
    }
    if !model_path_exists(path) {
        return Err(format!("model file not found: {path}"));
    }
    let result = GltfImporter::import(GltfImportTask {
        file: path.to_string(),
        import: GltfImport::WholeFile,
    });
    if result.models.is_empty() {
        let errors = result
            .errors
            .iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>();
        return Err(if errors.is_empty() {
            format!("model contains no meshes: {path}")
        } else {
            errors.join("; ")
        });
    }
    Ok(result)
}

fn primary_animation(animations: &[std::sync::Arc<AnimationClip>]) -> Option<&AnimationClip> {
    animations
        .iter()
        .map(|clip| clip.as_ref())
        .find(|clip| clip.duration.is_finite() && clip.duration > 0.0)
}

/// Renders a small software-shaded RGBA8 thumbnail for a glTF model asset.
///
/// The thumbnail is generated from the imported mesh geometry without GPU
/// access, so it can be shown in Project Explorer cards and cached by the UI.
/// Models without usable geometry return an error and callers fall back to the
/// asset-kind badge. The returned animation duration lets editors load animated
/// hover frames lazily.
pub fn render_model_thumbnail(
    path: impl Into<String>,
    size: u32,
) -> Result<ModelThumbnail, String> {
    let path = path.into();
    let result = import_thumbnail_models(&path)?;
    let preview = render_descriptors_thumbnail(&result.models, size)?;
    let animation_duration = primary_animation(&result.animations).map(|clip| clip.duration);
    Ok(ModelThumbnail {
        preview,
        animation_duration,
    })
}

/// Renders evenly spaced thumbnail frames for the primary animation clip.
///
/// This is intended for hover previews: callers render and cache the frames
/// the first time a model card is hovered, then advance the frame index while
/// the pointer remains over the card. Scale `frame_count` with the clip
/// duration to keep different animations playing at a consistent frame rate.
/// Models without an animation clip return an error.
pub fn render_model_thumbnail_animation(
    path: impl Into<String>,
    size: u32,
    frame_count: u32,
) -> Result<ModelThumbnailAnimation, String> {
    let path = path.into();
    let result = import_thumbnail_models(&path)?;
    let clip = primary_animation(&result.animations)
        .ok_or_else(|| format!("model has no animations: {path}"))?;
    let frame_count = frame_count.clamp(2, 128);
    let duration = clip.duration;
    let models = thumbnail_models(&result.models);
    let mut frames = Vec::with_capacity(frame_count as usize);
    for frame in 0..frame_count {
        let time = duration * frame as f32 / frame_count as f32;
        frames.push(render_thumbnail_frame(&models, Some((clip, time)), size)?);
    }
    Ok(ModelThumbnailAnimation { frames, duration })
}

fn render_descriptors_thumbnail(
    descriptors: &[ModelDescriptor],
    size: u32,
) -> Result<EmbeddedTexturePreview, String> {
    let models = thumbnail_models(descriptors);
    render_thumbnail_frame(&models, None, size)
}

struct ThumbnailModel<'a> {
    descriptor: &'a ModelDescriptor,
    transforms: Vec<Transform>,
    material: ThumbnailMaterial,
}

fn thumbnail_models(descriptors: &[ModelDescriptor]) -> Vec<ThumbnailModel<'_>> {
    descriptors
        .iter()
        .filter(|descriptor| {
            !descriptor.mesh.vertices.is_empty() && descriptor.mesh.indices.len() >= 3
        })
        .map(|descriptor| {
            let transforms = if descriptor.transforms.is_empty() {
                vec![Transform::identity()]
            } else {
                descriptor.transforms.values().copied().collect()
            };
            let material = descriptor
                .materials
                .first()
                .map(|material| ThumbnailMaterial::from_descriptor(material))
                .unwrap_or_else(ThumbnailMaterial::simple);
            ThumbnailModel {
                descriptor,
                transforms,
                material,
            }
        })
        .collect()
}

struct ThumbnailRenderPart<'a> {
    vertices: &'a [ignit_vertex::Vertex],
    indices: &'a [u32],
    transforms: &'a [Transform],
    material: &'a ThumbnailMaterial,
}

fn render_thumbnail_frame(
    models: &[ThumbnailModel<'_>],
    clip: Option<(&AnimationClip, f32)>,
    size: u32,
) -> Result<EmbeddedTexturePreview, String> {
    let owned_vertices: Vec<Option<Vec<ignit_vertex::Vertex>>> = models
        .iter()
        .map(|model| {
            let (clip, time) = clip?;
            let skin = model.descriptor.skin.as_ref()?;
            let skeleton_descriptor = model.descriptor.skeleton.as_ref()?;
            let mut skeleton = Skeleton::from_descriptor(skeleton_descriptor);
            skeleton.apply_clip(clip, time);
            skeleton.update_world(Matrix4::identity());
            Some(skin.skinned_vertices(&model.descriptor.mesh.vertices, skeleton.skin_matrices()))
        })
        .collect();
    let parts: Vec<ThumbnailRenderPart<'_>> = models
        .iter()
        .zip(&owned_vertices)
        .map(|(model, owned)| ThumbnailRenderPart {
            vertices: owned.as_deref().unwrap_or(&model.descriptor.mesh.vertices),
            indices: &model.descriptor.mesh.indices,
            transforms: &model.transforms,
            material: &model.material,
        })
        .collect();
    render_thumbnail_parts(&parts, size)
}

fn render_thumbnail_parts(
    parts: &[ThumbnailRenderPart<'_>],
    size: u32,
) -> Result<EmbeddedTexturePreview, String> {
    let size = size.clamp(8, MODEL_THUMBNAIL_MAX_SIZE);
    let mut min = Vector3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut max = Vector3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut triangle_count = 0_usize;
    for part in parts {
        for transform in part.transforms {
            for vertex in part.vertices {
                let world = transform.position
                    + transform.rotation * scaled(vertex.position, transform.scale);
                min.x = min.x.min(world.x);
                min.y = min.y.min(world.y);
                min.z = min.z.min(world.z);
                max.x = max.x.max(world.x);
                max.y = max.y.max(world.y);
                max.z = max.z.max(world.z);
            }
            triangle_count += part.indices.len() / 3;
        }
    }
    if triangle_count == 0 || !min.x.is_finite() {
        return Err("model contains no usable geometry".to_string());
    }

    let center = (min + max) * 0.5;
    let half_extent =
        ((max.x - min.x).max(max.y - min.y).max(max.z - min.z) * 0.5).max(1.0e-4) * 1.12;
    let camera_dir = Vector3::new(0.95, 0.65, 1.35).normalize();
    let forward = -camera_dir;
    let right = forward.cross(Vector3::unit_y()).normalize();
    let up = right.cross(forward);
    let key_dir = Vector3::new(-0.35, 0.78, 0.52).normalize();
    let fill_dir = Vector3::new(0.7, 0.25, 0.45).normalize();

    let mut pixels = vec![0_u8; (size * size * 4) as usize];
    for y in 0..size {
        let t = y as f32 / (size - 1).max(1) as f32;
        let shade = 26.0 + (1.0 - t) * 12.0;
        for x in 0..size {
            let offset = ((y * size + x) * 4) as usize;
            pixels[offset] = shade as u8;
            pixels[offset + 1] = (shade + 2.0) as u8;
            pixels[offset + 2] = (shade + 7.0) as u8;
            pixels[offset + 3] = 255;
        }
    }
    let mut depths = vec![f32::INFINITY; (size * size) as usize];

    let project = |point: Vector3<f32>| -> ([f32; 2], f32) {
        let relative = point - center;
        let x = relative.dot(right) / half_extent;
        let y = relative.dot(up) / half_extent;
        let screen_x = (x * 0.5 + 0.5) * size as f32;
        let screen_y = (0.5 - y * 0.5) * size as f32;
        ([screen_x, screen_y], relative.dot(forward))
    };

    for part in parts {
        let vertices = part.vertices;
        for transform in part.transforms {
            let world = |vertex: &ignit_vertex::Vertex| {
                transform.position + transform.rotation * scaled(vertex.position, transform.scale)
            };
            for triangle in part.indices.as_chunks::<3>().0 {
                let (i0, i1, i2) = (
                    triangle[0] as usize,
                    triangle[1] as usize,
                    triangle[2] as usize,
                );
                if i0 >= vertices.len() || i1 >= vertices.len() || i2 >= vertices.len() {
                    continue;
                }
                let p0 = world(&vertices[i0]);
                let p1 = world(&vertices[i1]);
                let p2 = world(&vertices[i2]);
                let mut face_normal = (p1 - p0).cross(p2 - p0);
                let length = face_normal.magnitude();
                if length <= 1.0e-8 {
                    continue;
                }
                face_normal /= length;
                if face_normal.dot(camera_dir) < 0.0 {
                    face_normal = -face_normal;
                }
                let (s0, d0) = project(p0);
                let (s1, d1) = project(p1);
                let (s2, d2) = project(p2);
                let area = (s1[0] - s0[0]) * (s2[1] - s0[1]) - (s1[1] - s0[1]) * (s2[0] - s0[0]);
                if area.abs() <= 1.0e-6 {
                    continue;
                }
                let min_x = s0[0].min(s1[0]).min(s2[0]).floor().max(0.0) as i32;
                let max_x = s0[0].max(s1[0]).max(s2[0]).ceil().min((size - 1) as f32) as i32;
                let min_y = s0[1].min(s1[1]).min(s2[1]).floor().max(0.0) as i32;
                let max_y = s0[1].max(s1[1]).max(s2[1]).ceil().min((size - 1) as f32) as i32;
                let uv0 = vertices[i0].uv;
                let uv1 = vertices[i1].uv;
                let uv2 = vertices[i2].uv;
                let n0 = normalized_or(transform.rotation * vertices[i0].normal, face_normal);
                let n1 = normalized_or(transform.rotation * vertices[i1].normal, face_normal);
                let n2 = normalized_or(transform.rotation * vertices[i2].normal, face_normal);
                let t0 = transform.rotation * vertices[i0].tangent;
                let t1 = transform.rotation * vertices[i1].tangent;
                let t2 = transform.rotation * vertices[i2].tangent;
                let b0 = transform.rotation * vertices[i0].bitangent;
                let b1 = transform.rotation * vertices[i1].bitangent;
                let b2 = transform.rotation * vertices[i2].bitangent;
                for py in min_y..=max_y {
                    for px in min_x..=max_x {
                        let sample_x = px as f32 + 0.5;
                        let sample_y = py as f32 + 0.5;
                        let w0 = ((s1[0] - sample_x) * (s2[1] - sample_y)
                            - (s1[1] - sample_y) * (s2[0] - sample_x))
                            / area;
                        let w1 = ((s2[0] - sample_x) * (s0[1] - sample_y)
                            - (s2[1] - sample_y) * (s0[0] - sample_x))
                            / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < -1.0e-4 || w1 < -1.0e-4 || w2 < -1.0e-4 {
                            continue;
                        }
                        let depth = w0 * d0 + w1 * d1 + w2 * d2;
                        let index = (py as u32 * size + px as u32) as usize;
                        if depth >= depths[index] {
                            continue;
                        }
                        depths[index] = depth;
                        let uv = uv0 * w0 + uv1 * w1 + uv2 * w2;
                        let surface = part.material.sample(uv);
                        let mut normal = normalized_or(n0 * w0 + n1 * w1 + n2 * w2, face_normal);
                        if normal.dot(face_normal) < 0.0 {
                            normal = -normal;
                        }
                        if let Some(tangent_space_normal) = surface.normal {
                            let tangent = normalized_or(
                                t0 * w0 + t1 * w1 + t2 * w2,
                                Vector3::new(1.0, 0.0, 0.0),
                            );
                            let tangent = normalized_or(
                                tangent - normal * normal.dot(tangent),
                                Vector3::new(1.0, 0.0, 0.0),
                            );
                            let bitangent = b0 * w0 + b1 * w1 + b2 * w2;
                            let bitangent = if bitangent.magnitude2() > 1.0e-8 {
                                normalized_or(
                                    bitangent
                                        - normal * normal.dot(bitangent)
                                        - tangent * tangent.dot(bitangent),
                                    normal.cross(tangent),
                                )
                            } else {
                                normal.cross(tangent)
                            };
                            normal = normalized_or(
                                tangent * tangent_space_normal.x
                                    + bitangent * tangent_space_normal.y
                                    + normal * tangent_space_normal.z,
                                normal,
                            );
                        }
                        let color = shade_thumbnail_surface(
                            &surface, normal, camera_dir, key_dir, fill_dir,
                        );
                        let offset = index * 4;
                        pixels[offset] = tone_mapped_srgb_channel(color[0]);
                        pixels[offset + 1] = tone_mapped_srgb_channel(color[1]);
                        pixels[offset + 2] = tone_mapped_srgb_channel(color[2]);
                        pixels[offset + 3] = 255;
                    }
                }
            }
        }
    }

    Ok(EmbeddedTexturePreview {
        width: size,
        height: size,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cgmath::{Quaternion, Vector2};
    use ignit_mesh::MeshDescriptor;
    use ignit_model::ModelDescriptor;
    use ignit_vertex::Vertex;

    use super::*;

    fn model_with_bounds() -> ModelDescriptor {
        let vertices = vec![
            Vertex {
                position: Vector3::new(-2.0, 0.0, -1.0),
                normal: Vector3::new(0.0, 1.0, 0.0),
                tangent: Vector3::new(1.0, 0.0, 0.0),
                bitangent: Vector3::new(0.0, 0.0, 1.0),
                uv: Vector2::new(0.0, 0.0),
            },
            Vertex {
                position: Vector3::new(2.0, 4.0, 1.0),
                normal: Vector3::new(0.0, 1.0, 0.0),
                tangent: Vector3::new(1.0, 0.0, 0.0),
                bitangent: Vector3::new(0.0, 0.0, 1.0),
                uv: Vector2::new(1.0, 1.0),
            },
            Vertex {
                position: Vector3::new(2.0, 0.0, 1.0),
                normal: Vector3::new(0.0, 1.0, 0.0),
                tangent: Vector3::new(1.0, 0.0, 0.0),
                bitangent: Vector3::new(0.0, 0.0, 1.0),
                uv: Vector2::new(1.0, 0.0),
            },
        ];
        let mut model = ModelDescriptor {
            label: "Preview".into(),
            mesh: Arc::new(MeshDescriptor::new(vertices, vec![0, 1, 2])),
            materials: Vec::new(),
            transforms: Default::default(),
            skin: None,
            skeleton: None,
        };
        model.add_transform(Transform::new(
            Vector3::new(1.0, 2.0, 3.0),
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
            Vector3::new(1.0, 1.0, 1.0),
        ));
        model
    }

    #[test]
    fn embedded_texture_preview_downscales_rgba_data() {
        let width = 512_u32;
        let height = 256_u32;
        let pixels = vec![200_u8; width as usize * height as usize * 4];
        let descriptor = TextureDescriptor::Data {
            pixels,
            size: ignit_texture::TextureSize {
                width,
                height,
                depth_or_array_layers: 1,
                base_mip: 0,
                mip_levels: 1,
            },
            usages: wgpu::TextureUsages::TEXTURE_BINDING,
            format: TextureFormat::Rgba8UnormSrgb,
            texture_dimension: wgpu::TextureDimension::D2,
            texture_view_dimension: wgpu::TextureViewDimension::D2,
            filter_mode: ignit_texture::FilterMode::linear(),
        };
        let preview = embedded_texture_preview(&descriptor).expect("embedded preview");
        assert_eq!((preview.width, preview.height), (256, 128));
        assert_eq!(preview.pixels.len(), 256 * 128 * 4);
        assert!(preview.pixels.iter().all(|value| *value == 200));
    }

    #[test]
    fn model_thumbnail_renders_lit_geometry() {
        let thumbnail =
            render_descriptors_thumbnail(&[model_with_bounds()], 64).expect("thumbnail renders");
        assert_eq!((thumbnail.width, thumbnail.height), (64, 64));
        assert_eq!(thumbnail.pixels.len(), 64 * 64 * 4);
        assert!(
            thumbnail
                .pixels
                .chunks_exact(4)
                .any(|pixel| pixel[0] > 80 && pixel[1] > 80 && pixel[2] > 80),
            "at least some model pixels are shaded brighter than the background"
        );
    }

    fn solid_texture(rgba: [u8; 4]) -> TextureDescriptor {
        let mut pixels = Vec::with_capacity(16 * 4);
        for _ in 0..16 {
            pixels.extend_from_slice(&rgba);
        }
        TextureDescriptor::Data {
            pixels,
            size: ignit_texture::TextureSize {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
                base_mip: 0,
                mip_levels: 1,
            },
            usages: wgpu::TextureUsages::TEXTURE_BINDING,
            format: TextureFormat::Rgba8UnormSrgb,
            texture_dimension: wgpu::TextureDimension::D2,
            texture_view_dimension: wgpu::TextureViewDimension::D2,
            filter_mode: ignit_texture::FilterMode::linear(),
        }
    }

    #[test]
    fn model_thumbnail_samples_albedo_without_adding_unbound_emissive_factor() {
        use ignit_shader_pbr::{
            MATERIAL_TEXTURE_ALBEDO, MATERIAL_TEXTURE_EMISSIVE, PBRMaterialShaderDescriptor,
        };

        let mut model = model_with_bounds();
        let mut pbr = PBRMaterialShaderDescriptor::default();
        pbr.name = Some("Blue".into());
        pbr.albedo = solid_texture([20, 40, 220, 255]);
        pbr.emissive = solid_texture([0, 0, 0, 255]);
        pbr.texture_flags = MATERIAL_TEXTURE_ALBEDO | MATERIAL_TEXTURE_EMISSIVE;
        model.materials = vec![Arc::new(MaterialShaderDescriptor::from(pbr))];
        let thumbnail =
            render_descriptors_thumbnail(&[model], 64).expect("textured thumbnail renders");
        let blue_pixels = thumbnail
            .pixels
            .chunks_exact(4)
            .filter(|pixel| pixel[2] > 80 && pixel[2] > pixel[0].saturating_add(20))
            .count();
        assert!(
            blue_pixels > 20,
            "albedo texture supplies the thumbnail colour, not a solid emissive white"
        );
    }

    #[test]
    fn animated_thumbnail_frames_follow_skinned_joint_motion() {
        use cgmath::{Matrix4, SquareMatrix};
        use ignit_animation::{
            AnimationChannel, AnimationPath, AnimationSampler, AnimationValue, Interpolation,
            JointDescriptor, SkeletonDescriptor, SkinData,
        };

        let vertices = vec![
            Vertex {
                position: Vector3::new(-1.0, 0.0, 0.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
                tangent: Vector3::new(1.0, 0.0, 0.0),
                bitangent: Vector3::new(0.0, 1.0, 0.0),
                uv: Vector2::new(0.0, 0.0),
            },
            Vertex {
                position: Vector3::new(1.0, 0.0, 0.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
                tangent: Vector3::new(1.0, 0.0, 0.0),
                bitangent: Vector3::new(0.0, 1.0, 0.0),
                uv: Vector2::new(1.0, 0.0),
            },
            Vertex {
                position: Vector3::new(0.0, 2.0, 0.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
                tangent: Vector3::new(1.0, 0.0, 0.0),
                bitangent: Vector3::new(0.0, 1.0, 0.0),
                uv: Vector2::new(0.5, 1.0),
            },
        ];
        let model = ModelDescriptor {
            label: "Animated".into(),
            mesh: Arc::new(MeshDescriptor::new(vertices, vec![0, 1, 2])),
            materials: Vec::new(),
            transforms: Default::default(),
            skin: Some(Arc::new(SkinData::new(
                vec![[0; 4], [0; 4], [1, 0, 0, 0]],
                vec![
                    [1.0, 0.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0, 0.0],
                ],
            ))),
            skeleton: Some(Arc::new(SkeletonDescriptor {
                joints: vec![
                    JointDescriptor {
                        node_index: 0,
                        name: "root".into(),
                        parent: None,
                        rest: Transform::identity(),
                    },
                    JointDescriptor {
                        node_index: 1,
                        name: "tip".into(),
                        parent: Some(0),
                        rest: Transform::identity(),
                    },
                ],
                inverse_bind_matrices: vec![Matrix4::identity(), Matrix4::identity()],
            })),
        };
        let clip = AnimationClip::new(
            "Move tip",
            vec![AnimationChannel {
                node_index: 1,
                path: AnimationPath::Translation,
                sampler: AnimationSampler::new(
                    vec![0.0, 1.0],
                    vec![
                        AnimationValue::Vec3(Vector3::new(0.0, 0.0, 0.0)),
                        AnimationValue::Vec3(Vector3::new(1.5, 0.0, 0.0)),
                    ],
                    Interpolation::Linear,
                ),
            }],
        );
        let descriptors = [model];
        let models = thumbnail_models(&descriptors);
        let start = render_thumbnail_frame(&models, Some((&clip, 0.0)), 64).expect("start frame");
        let end = render_thumbnail_frame(&models, Some((&clip, 1.0)), 64).expect("end frame");
        assert_ne!(
            start.pixels, end.pixels,
            "animation poses change thumbnail pixels"
        );
    }

    #[test]
    fn inspect_model_rejects_empty_and_missing_paths() {
        assert!(inspect_model("").unwrap_err().contains("empty"));
        assert!(
            inspect_model("Models/definitely-missing-model-for-test.glb")
                .unwrap_err()
                .contains("not found")
        );
    }

    #[test]
    fn summary_reports_geometry_bounds_and_suggested_fit() {
        let data =
            ModelPreviewData::from_descriptors("Models/Test.glb", &[model_with_bounds()], vec![]);
        assert_eq!(data.vertex_count, 3);
        assert_eq!(data.triangle_count, 1);
        assert_eq!(data.parts.len(), 1);
        assert_eq!(data.size(), [4.0, 4.0, 2.0]);
        assert_eq!(data.bounds_min, [-1.0, 2.0, 2.0]);
        assert_eq!(data.bounds_max, [3.0, 6.0, 4.0]);

        let fit = data.suggested_transform(2.0);
        assert!((fit.scale[0] - 0.5).abs() < 1.0e-5);
        assert!((fit.position[0] - -0.5).abs() < 1.0e-5);
        assert!((fit.position[1] - -1.0).abs() < 1.0e-5);
        assert!((fit.position[2] - -1.5).abs() < 1.0e-5);
    }
}
