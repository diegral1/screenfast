struct BlurUniform { step: vec4<f32>, scale: vec4<f32> };
@group(0) @binding(0) var<uniform> u: BlurUniform;
@group(0) @binding(1) var u_sampler: sampler;
@group(0) @binding(2) var u_texture: texture_2d<f32>;
fn tap(uv: vec2<f32>) -> vec4<f32> { return textureSample(u_texture, u_sampler, clamp(uv, vec2<f32>(0.0), u.scale.zw)); }
@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let uv = input.uv * u.scale.xy; let step = u.step.xy; var sum = tap(uv) * 0.2042;
    sum = sum + (tap(uv + step) + tap(uv - step)) * 0.1802;
    sum = sum + (tap(uv + step * 2.0) + tap(uv - step * 2.0)) * 0.1238;
    sum = sum + (tap(uv + step * 3.0) + tap(uv - step * 3.0)) * 0.0663;
    sum = sum + (tap(uv + step * 4.0) + tap(uv - step * 4.0)) * 0.0276; return sum;
}
