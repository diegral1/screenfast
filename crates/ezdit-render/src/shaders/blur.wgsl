struct BlurUniform { texel: vec4<f32> }; @group(0) @binding(0) var<uniform> u: BlurUniform;
@group(0) @binding(1) var u_sampler: sampler;
@group(0) @binding(2) var u_texture: texture_2d<f32>;
@group(0) @binding(3) var u_texture_blend: texture_2d<f32>;
@fragment
fn fs_downsample(input: VertexOut) -> @location(0) vec4<f32> {
    let uv = input.uv; let t = u.texel.xy; var sum = textureSample(u_texture, u_sampler, uv) * 4.0;
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(-t.x, -t.y));
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(t.x, -t.y));
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(-t.x, t.y));
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(t.x, t.y)); return sum / 8.0;
}
@fragment
fn fs_upsample(input: VertexOut) -> @location(0) vec4<f32> {
    let uv = input.uv; let t = u.texel.xy; var sum = textureSample(u_texture, u_sampler, uv) * 4.0;
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(-t.x, 0.0)) * 2.0;
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(t.x, 0.0)) * 2.0;
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(0.0, -t.y)) * 2.0;
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(0.0, t.y)) * 2.0;
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(-t.x, -t.y));
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(t.x, -t.y));
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(-t.x, t.y));
    sum += textureSample(u_texture, u_sampler, uv + vec2<f32>(t.x, t.y)); return sum / 16.0;
}
@fragment
fn fs_blend(input: VertexOut) -> @location(0) vec4<f32> {
    let shallower = textureSample(u_texture, u_sampler, input.uv);
    return mix(shallower, textureSample(u_texture_blend, u_sampler, input.uv), clamp(u.texel.z, 0.0, 1.0));
}
