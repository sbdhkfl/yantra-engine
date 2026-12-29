// Yantra shadow-map pass: renders opaque geometry depth from the sun's point of
// view. Uses the same DrawUniform (group 1) as the main pass so one dynamic
// uniform buffer feeds both passes.

struct ShadowUniform {
    light_view_proj: mat4x4<f32>,
};

struct DrawUniform {
    model: mat4x4<f32>,
    tint: vec4<f32>,
    emissive: vec4<f32>,
    params: vec4<f32>,
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> shadow_scene: ShadowUniform;
@group(1) @binding(0) var<uniform> draw: DrawUniform;

@vertex
fn vs_shadow(@location(0) pos: vec3<f32>) -> @builtin(position) vec4<f32> {
    return shadow_scene.light_view_proj * draw.model * vec4<f32>(pos, 1.0);
}
