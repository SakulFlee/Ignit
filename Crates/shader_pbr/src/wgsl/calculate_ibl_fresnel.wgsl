/// Fresnel term shared by the diffuse and specular IBL terms.
///
/// Screen-space reflections reuse the same function so a reflected surface's
/// Fresnel response cannot drift from the environment-lit response.
fn calculate_ibl_fresnel(pbr: PBRData) -> vec3<f32> {
    let F0 = mix(vec3(F0_DEFAULT), pbr.albedo, pbr.metallic);
    return fresnel_schlick_roughness(pbr.NdotV, F0, pbr.roughness);
}
