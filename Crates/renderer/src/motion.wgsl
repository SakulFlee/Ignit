// Per-object motion vectors for temporal anti-aliasing.
//
// The pass reruns each opaque model's position-only vertex transform with the
// current jittered view-projection (so rasterization and depth testing match
// the scene's depth buffer exactly) while also projecting the same local
// vertex with the previous frame's model matrix and jittered view-projection.
// The fragment output stores the previous-frame UV and distance from the
// previous camera. Pixels whose historical depth disagrees with that distance
// are disocclusions and are rejected by the TAA resolve.

struct MotionParams {
    // Current frame's jittered view-projection, matching the camera uniform
    // consumed by the scene material shaders.
    current_clip_from_world: mat4x4<f32>,
    // Previous frame's jittered view-projection, used to reproject geometry
    // into the previous frame's pixel grid.
    previous_clip_from_world: mat4x4<f32>,
    // Previous frame's world-space camera position.
    previous_camera_position: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: MotionParams;

struct VertexInput {
    @location(0) position: vec3<f32>,
}

struct CurrentInstanceData {
    @location(5) model_space_matrix_0: vec4<f32>,
    @location(6) model_space_matrix_1: vec4<f32>,
    @location(7) model_space_matrix_2: vec4<f32>,
    @location(8) model_space_matrix_3: vec4<f32>,
}

struct PreviousInstanceData {
    @location(9) model_space_matrix_0: vec4<f32>,
    @location(10) model_space_matrix_1: vec4<f32>,
    @location(11) model_space_matrix_2: vec4<f32>,
    @location(12) model_space_matrix_3: vec4<f32>,
}

struct MotionVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) previous_world_position: vec3<f32>,
}

struct MotionOutput {
    // Previous-frame UV in top-left-origin texture coordinates.
    @location(0) previous_uv: vec2<f32>,
    // Distance from the previous camera to this surface point, or negative
    // when the point was behind the previous camera or outside its clip range.
    @location(1) previous_distance: f32,
}

@vertex
fn vs_main(
    vertex: VertexInput,
    current_instance: CurrentInstanceData,
    previous_instance: PreviousInstanceData,
) -> MotionVertexOutput {
    let current_model = mat4x4<f32>(
        current_instance.model_space_matrix_0,
        current_instance.model_space_matrix_1,
        current_instance.model_space_matrix_2,
        current_instance.model_space_matrix_3,
    );
    let previous_model = mat4x4<f32>(
        previous_instance.model_space_matrix_0,
        previous_instance.model_space_matrix_1,
        previous_instance.model_space_matrix_2,
        previous_instance.model_space_matrix_3,
    );

    let local_position = vec4<f32>(vertex.position, 1.0);
    let current_world = current_model * local_position;
    let previous_world = previous_model * local_position;

    var out: MotionVertexOutput;
    out.position = params.current_clip_from_world * current_world;
    out.previous_world_position = previous_world.xyz;
    return out;
}

@fragment
fn fs_main(input: MotionVertexOutput) -> MotionOutput {
    let previous_clip =
        params.previous_clip_from_world * vec4<f32>(input.previous_world_position, 1.0);

    var out: MotionOutput;
    out.previous_uv = vec2<f32>(0.0, 0.0);
    out.previous_distance = -1.0;

    if (previous_clip.w > 1.0e-6) {
        let ndc = previous_clip.xyz / previous_clip.w;
        if (ndc.z >= 0.0 && ndc.z <= 1.0) {
            out.previous_uv = vec2<f32>(
                ndc.x * 0.5 + 0.5,
                0.5 - ndc.y * 0.5,
            );
            out.previous_distance = distance(
                input.previous_world_position,
                params.previous_camera_position.xyz,
            );
        }
    }

    return out;
}
