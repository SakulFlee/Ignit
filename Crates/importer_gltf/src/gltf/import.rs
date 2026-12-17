use crate::gltf::SpecificGltfImport;

/// Selects how much of a glTF document an import request should process.
#[derive(Debug)]
pub enum GltfImport {
    /// Import every supported object in the active scene.
    WholeFile,
    /// Import only the named targets listed in the vector.
    ///
    /// Each entry selects one object by label and [`crate::gltf::GltfImportType`].
    Specific(Vec<SpecificGltfImport>),
}
