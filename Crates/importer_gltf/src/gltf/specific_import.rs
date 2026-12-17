use crate::gltf::GltfImportType;

/// One targeted object to import from a glTF document.
///
/// Used inside [`crate::gltf::GltfImport::Specific`] to request a single scene,
/// model, camera, or light by its glTF label instead of importing the whole
/// active scene.
#[derive(Debug)]
pub struct SpecificGltfImport {
    /// Kind of object to look for.
    pub import_type: GltfImportType,
    /// glTF node or object label matching the target.
    pub label: String,
}
