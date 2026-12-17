use crate::gltf::SpecificGltfImport;
use std::error::Error;
use std::fmt::{Display, Formatter};

/// Error returned when a targeted glTF import cannot be satisfied.
#[derive(Debug)]
pub enum GltfError {
    /// The requested glTF feature or object kind is not supported.
    Unsupported,
    /// No glTF object matched the targeted label and import type.
    NotFound(SpecificGltfImport),
}

impl Display for GltfError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            GltfError::Unsupported => write!(f, "Unsupported!"),
            GltfError::NotFound(import) => {
                write!(f, "Couldn't find specific glTF import: {import:?}")
            }
        }
    }
}

impl Error for GltfError {}
