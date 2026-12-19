struct Camera {
    projection: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct Fragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) shade: f32,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) shade: f32) -> Fragment {
    return Fragment(camera.projection * vec4<f32>(position, 1.0), uv, shade);
}

@fragment
fn fs_main(fragment: Fragment) -> @location(0) vec4<f32> {
    let pixel = textureSample(atlas, atlas_sampler, fragment.uv);
    if pixel.a < 0.13 {
        discard;
    }
    return vec4<f32>(pixel.rgb * fragment.shade, 1.0);
}
