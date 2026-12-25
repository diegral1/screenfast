struct CaptureUniform { uv_rect: vec4<f32> }; @group(0) @binding(0) var<uniform> u: CaptureUniform;
@group(0) @binding(1) var u_sampler: sampler;
@group(0) @binding(2) var u_texture: texture_2d<f32>;
@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> { return textureSample(u_texture, u_sampler, u.uv_rect.xy + input.uv * u.uv_rect.zw); }
