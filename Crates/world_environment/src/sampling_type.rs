/// Filtering strategy used when generating specular reflection mip levels.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
pub enum SamplingType {
    /// Importance-sample the environment per roughness level (highest quality).
    ImportanceSampling,
    /// Prefilter with a Gaussian blur.
    GaussianBlur,
    /// Prefilter with a box blur.
    BoxBlur,
}

impl SamplingType {
    /// Returns the numeric discriminant passed to the mip-generation shader.
    pub fn to_u32(&self) -> u32 {
        match self {
            SamplingType::ImportanceSampling => 0,
            SamplingType::GaussianBlur => 1,
            SamplingType::BoxBlur => 2,
        }
    }

    /// Returns the little-endian bytes of [`Self::to_u32`] for shader uniforms.
    pub fn to_le_bytes(&self) -> [u8; 4] {
        let u = self.to_u32();
        u.to_le_bytes()
    }
}
