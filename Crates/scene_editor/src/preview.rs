//! Headless model and material inspection for the editor preview window.

use std::collections::HashMap;

use cgmath::Vector3;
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
