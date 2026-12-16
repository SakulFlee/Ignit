use ignit_shader_preprocessor::ShaderPreprocessorError;
use ignit_texture::TextureError;
use std::{
    error::Error,
    fmt::{Display, Formatter, Result},
};

/// Errors produced while building a shader module or its bind group.
#[derive(Debug)]
pub enum ShaderError {
    /// The node preprocessor could not resolve the shader source.
    ShaderPreprocessor(ShaderPreprocessorError),
    /// A declared texture variable failed to load or realize.
    Texture(TextureError),
    /// A realized variable at `binding` did not match the expected type.
    VariableTypeMismatch {
        /// Zero-based binding index.
        binding: u32,
        /// Expected variable kind for diagnostics.
        expected: &'static str,
    },
    /// A required variable was not present at `binding`.
    MissingVariable {
        /// Zero-based binding index.
        binding: u32,
    },
}

impl Display for ShaderError {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match self {
            Self::ShaderPreprocessor(e) => write!(f, "Shader preprocessor error: {e:?}"),
            Self::Texture(e) => write!(f, "Texture error: {e:?}"),
            Self::VariableTypeMismatch { binding, expected } => {
                write!(
                    f,
                    "Variable at binding {binding} is not the expected type ({expected})"
                )
            }
            Self::MissingVariable { binding } => {
                write!(
                    f,
                    "Expected variable at binding {binding} but it was not found"
                )
            }
        }
    }
}

impl Error for ShaderError {}
