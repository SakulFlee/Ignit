// Static star-field cubemap generation.
//
// Writes the hash-based star field (without the gradient or the moving
// sun/moon) into the specular cubemap. The PBR shaders evaluate the gradient
// and discs analytically and sample this cube only for the stars, so the star
// field never has to be regenerated while the sky clock runs.

@group(0) @binding(0) var<uniform> params: SkyParams;
@group(0) @binding(1) var dst: texture_storage_2d_array<rgba16float, write>;

struct Face {
    forward: vec3<f32>,
    up: vec3<f32>,
    right: vec3<f32>,
}

fn gid_z_to_face(gid_z: u32) -> Face {
    switch gid_z {
        case 0u: { // +X
            return Face(vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, -1.0));
        }
        case 1u: { // -X
            return Face(vec3(-1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 1.0));
        }
        case 2u: { // +Y
            return Face(vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, -1.0), vec3(1.0, 0.0, 0.0));
        }
        case 3u: { // -Y
            return Face(vec3(0.0, -1.0, 0.0), vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0));
        }
        case 4u: { // +Z
            return Face(vec3(0.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), vec3(1.0, 0.0, 0.0));
        }
        case 5u: { // -Z
            return Face(vec3(0.0, 0.0, -1.0), vec3(0.0, 1.0, 0.0), vec3(-1.0, 0.0, 0.0));
        }
        default {
            return Face(vec3(0.0, 0.0, 0.0), vec3(0.0, 0.0, 0.0), vec3(0.0, 0.0, 0.0));
        }
    }
}

@compute
@workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst).xy;
    if gid.x >= dims.x || gid.y >= dims.y {
        return;
    }

    let face = gid_z_to_face(gid.z);
    let face_size = vec2<f32>(dims);
    // A star's Gaussian footprint is smaller than one texel. Averaging a 4×4
    // grid inside each texel keeps sub-texel stars from disappearing or
    // aliasing when the map is sampled in reflections.
    let texel_size = 2.0 / face_size;
    let base_uv = vec2<f32>(gid.xy) / face_size * 2.0 - 1.0;

    var stars = vec3<f32>(0.0);
    for (var j: u32 = 0u; j < 4u; j = j + 1u) {
        for (var i: u32 = 0u; i < 4u; i = i + 1u) {
            let offset = (vec2<f32>(f32(i), f32(j)) + vec2<f32>(0.5)) / 4.0;
            let cube_uv = base_uv + offset * texel_size;
            let D = normalize(face.forward + face.right * cube_uv.x - face.up * cube_uv.y);
            stars += star_color(D, params.star_density);
        }
    }

    textureStore(dst, gid.xy, gid.z, vec4<f32>(stars / 16.0, 1.0));
}
