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
    let cube_uv = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(dims) * 2.0 - 1.0;
    let D = normalize(face.forward + face.right * cube_uv.x - face.up * cube_uv.y);

    let stars = star_color(D, params.star_density);
    textureStore(dst, gid.xy, gid.z, vec4<f32>(stars, 0.0, 0.0, 1.0));
}
