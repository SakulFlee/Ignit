use ignit_texture::{BufferDescriptor, TextureDescriptor};
use wgpu::{SamplerBindingType, TextureSampleType};

/// The declaration of one shader binding, used to build layouts and realize
/// runtime variables.
#[derive(Debug, Eq, PartialEq, Hash, Clone)]
pub enum VariableType {
    /// A uniform/storage buffer binding.
    Buffer(BufferDescriptor),
    /// A sampled texture plus sampler binding pair.
    Texture {
        /// Texture descriptor used to create the GPU texture.
        descriptor: Box<TextureDescriptor>,
        /// Sample type exposed to the shader.
        sample_type: TextureSampleType,
        /// Sampler binding type.
        sampler_binding_type: SamplerBindingType,
    },
}
