struct TextUniform { rect: vec4<f32>, resolution: vec4<f32>, params: vec4<f32> };
@group(0) @binding(0) var<uniform> u: TextUniform;
@group(0) @binding(1) var u_sampler: sampler;
@group(0) @binding(2) var u_texture: texture_2d<f32>;
struct VertexOut { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let a = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u)); let px = u.rect.xy + a * u.rect.zw;
    var out: VertexOut;
    out.position = vec4<f32>(px.x / max(u.resolution.x, 1.0) * 2.0 - 1.0, 1.0 - px.y / max(u.resolution.y, 1.0) * 2.0, 0.0, 1.0);
    out.uv = a; return out;
}
@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> { return textureSample(u_texture, u_sampler, input.uv) * u.params.x; }
