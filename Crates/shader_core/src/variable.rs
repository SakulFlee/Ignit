use wgpu::Buffer;

use ignit_texture::Texture;

/// A realized shader binding resource.
#[derive(Debug, PartialEq, Eq, Hash)]
pub enum Variable {
    /// A GPU buffer binding.
    Buffer(Buffer),
    /// A texture binding with its sampler.
    Texture(Texture),
}
