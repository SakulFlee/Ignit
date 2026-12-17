use crate::gltf::GltfImport;

/// Description of a single synchronous glTF import request.
///
/// Passed to [`crate::gltf::GltfImporter`]'s entry points to select the asset
/// file and the [`GltfImport`] mode (whole document or targeted objects).
#[derive(Debug)]
pub struct GltfImportTask {
    /// Asset path of the `.gltf` or `.glb` file, relative to the file-manager
    /// root.
    pub file: String,
    /// Which portion of the document to import.
    pub import: GltfImport,
}
