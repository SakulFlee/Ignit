/// Specular IBL term before occlusion and the global ambient scale.
///
/// Screen-space reflections replace `pbr.ibl_specular` with radiance sampled
/// from the rendered scene, then call this function again so the difference
/// between the two calls is exactly the reflection delta.
fn calculate_specular_ibl(pbr: PBRData) -> vec3<f32> {
    let F = calculate_ibl_fresnel(pbr);
    return pbr.ibl_specular * (F * pbr.brdf_lut.x + pbr.brdf_lut.y);
}
