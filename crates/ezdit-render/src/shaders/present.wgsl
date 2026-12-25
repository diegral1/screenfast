@group(0) @binding(0) var u_sampler: sampler;
@group(0) @binding(1) var u_texture: texture_2d<f32>;
@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> { return textureSample(u_texture, u_sampler, input.uv); }
