fn calculate_diffuse_ibl(pbr: PBRData) -> vec3<f32> {
    let F = calculate_ibl_fresnel(pbr);

    let diffuse_color = (pbr.albedo * (vec3(1.0) - F) + 0.0001) * (1.0 - pbr.metallic + 0.0001);
    return pbr.ibl_diffuse * diffuse_color;
}
