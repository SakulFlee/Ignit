/// Kind of glTF object targeted by a [`crate::gltf::SpecificGltfImport`].
#[derive(Debug)]
pub enum GltfImportType {
    /// A glTF scene node subtree imported as models.
    Scene,
    /// A single mesh/model node selected by label.
    Model,
    /// A camera attached to a node selected by label.
    Camera,
    /// A `KHR_lights_punctual` light attached to a node selected by label.
    Light,
}
