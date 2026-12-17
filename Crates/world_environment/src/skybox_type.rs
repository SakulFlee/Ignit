/// Which environment map a skybox draw samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkyboxType {
    /// Draw the diffuse irradiance cubemap instead of the specular sky.
    Diffuse,
    /// Draw the specular cubemap at the given roughness mip level.
    Specular {
        /// Mip level to sample; `0` is the sharp base sky.
        lod: u8,
    },
}

impl Default for SkyboxType {
    fn default() -> Self {
        Self::Specular { lod: 0 }
    }
}
