fn calculate_ambient_ibl(pbr: PBRData) -> vec3<f32> {
    return (calculate_diffuse_ibl(pbr) + calculate_specular_ibl(pbr))
        * pbr.occlusion
        * AMBIENT_INTENSITY;
}
